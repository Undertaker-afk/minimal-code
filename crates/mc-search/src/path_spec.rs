use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
use mc_core::PathKey;

use crate::SearchError;

/// Candidate file resolved relative to the workspace root.
#[derive(Clone, Debug)]
pub(crate) struct CandidateFile {
    pub abs_path: PathBuf,
    pub rel_key: PathKey,
}

/// Parsed `path` specification supporting files, directories, globs, `;`-lists,
/// and `!glob` exclusions.
pub(crate) struct PathPlan {
    walk_roots: Vec<PathBuf>,
    explicit_files: HashSet<PathKey>,
    explicit_dirs: Vec<PathKey>,
    include_globs: Option<GlobSet>,
    exclude_globs: Option<GlobSet>,
    pub is_single_file: bool,
}

impl PathPlan {
    pub fn build(workspace_root: &Path, raw_path: Option<&str>) -> Result<Self, SearchError> {
        let raw = raw_path.unwrap_or("").trim();
        let mut includes = Vec::new();
        let mut excludes = Vec::new();

        for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let norm = seg.replace('\\', "/");
            if let Some(excl) = norm.strip_prefix('!') {
                let excl = excl.trim();
                if !excl.is_empty() {
                    excludes.push(excl.to_string());
                }
            } else {
                includes.push(norm);
            }
        }

        let exclude_globs = build_glob_set(&excludes, true)?;

        if includes.is_empty() {
            return Ok(Self {
                walk_roots: vec![workspace_root.to_path_buf()],
                explicit_files: HashSet::new(),
                explicit_dirs: Vec::new(),
                include_globs: None,
                exclude_globs,
                is_single_file: false,
            });
        }

        let mut walk_roots = Vec::new();
        let mut explicit_files = HashSet::new();
        let mut explicit_dirs = Vec::new();
        let mut glob_patterns = Vec::new();
        let mut saw_root_dir = false;

        for inc in &includes {
            if has_glob_meta(inc) {
                glob_patterns.push(inc.clone());
                let prefix_dir = glob_dir_prefix(inc);
                let walk_target = if prefix_dir.is_empty() {
                    workspace_root.to_path_buf()
                } else {
                    workspace_root.join(&prefix_dir)
                };
                if walk_target.exists() {
                    walk_roots.push(walk_target);
                }
                continue;
            }

            let cleaned = strip_dot_slash(inc);
            if cleaned.is_empty() || cleaned == "." {
                saw_root_dir = true;
                walk_roots.push(workspace_root.to_path_buf());
                continue;
            }

            let resolved = resolve_against_root(workspace_root, cleaned);
            if !resolved.exists() {
                return Err(SearchError::PathNotFound(inc.clone()));
            }

            let key = to_path_key(workspace_root, &resolved);
            if resolved.is_file() {
                explicit_files.insert(key);
                walk_roots.push(resolved);
            } else if resolved.is_dir() {
                explicit_dirs.push(key);
                walk_roots.push(resolved);
            }
        }

        let include_globs = build_glob_set(&glob_patterns, false)?;
        let is_single_file = includes.len() == 1
            && explicit_files.len() == 1
            && explicit_dirs.is_empty()
            && glob_patterns.is_empty()
            && !saw_root_dir;

        // If the root directory itself is included, walking it covers all subdirs.
        if saw_root_dir {
            explicit_dirs.clear();
            walk_roots = vec![workspace_root.to_path_buf()];
        } else {
            dedup_paths(&mut walk_roots);
        }

        Ok(Self {
            walk_roots,
            explicit_files,
            explicit_dirs,
            include_globs,
            exclude_globs,
            is_single_file,
        })
    }

    /// Walk all matching non-ignored files in deterministic lexicographical order.
    pub fn walk_files(&self, workspace_root: &Path) -> Vec<CandidateFile> {
        if self.walk_roots.is_empty() {
            return Vec::new();
        }

        let mut builder = WalkBuilder::empty();
        for root in &self.walk_roots {
            builder.add(root);
        }
        builder
            .require_git(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .ignore(true)
            .hidden(true)
            .sort_by_file_name(|a, b| a.cmp(b));

        let mut seen = HashSet::new();
        let mut out = Vec::new();

        for entry in builder.build() {
            let Ok(entry) = entry else {
                continue;
            };
            let is_file = entry.file_type().is_some_and(|ft| ft.is_file());
            if !is_file {
                continue;
            }

            let abs_path = entry.into_path();
            if !seen.insert(abs_path.clone()) {
                continue;
            }

            let rel_key = to_path_key(workspace_root, &abs_path);
            if !self.matches_path(&rel_key) {
                continue;
            }

            out.push(CandidateFile { abs_path, rel_key });
        }

        out.sort_by(|a, b| a.rel_key.cmp(&b.rel_key));
        out
    }

    fn matches_path(&self, key: &PathKey) -> bool {
        let s = key.0.as_str();
        if let Some(excl) = &self.exclude_globs
            && excl.is_match(s)
        {
            return false;
        }

        let has_positive_filter = !self.explicit_files.is_empty()
            || !self.explicit_dirs.is_empty()
            || self.include_globs.is_some();
        if !has_positive_filter {
            return true;
        }

        if self.explicit_files.contains(key) {
            return true;
        }
        for dir in &self.explicit_dirs {
            if s == dir.0 || (s.starts_with(&dir.0) && s.as_bytes().get(dir.0.len()) == Some(&b'/'))
            {
                return true;
            }
        }
        if let Some(inc) = &self.include_globs
            && inc.is_match(s)
        {
            return true;
        }
        false
    }
}

fn has_glob_meta(s: &str) -> bool {
    s.bytes().any(|b| matches!(b, b'*' | b'?' | b'[' | b'{'))
}

fn strip_dot_slash(s: &str) -> &str {
    let mut cur = s;
    while let Some(rest) = cur.strip_prefix("./") {
        cur = rest;
    }
    cur
}

fn resolve_against_root(root: &Path, rel_or_abs: &str) -> PathBuf {
    let p = Path::new(rel_or_abs);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    }
}

fn glob_dir_prefix(glob: &str) -> String {
    let cleaned = strip_dot_slash(glob).trim_start_matches('/');
    let mut parts = Vec::new();
    for comp in cleaned.split('/') {
        if comp.is_empty() || has_glob_meta(comp) {
            break;
        }
        parts.push(comp);
    }
    parts.join("/")
}

fn build_glob_set(patterns: &[String], is_exclude: bool) -> Result<Option<GlobSet>, SearchError> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut builder = GlobSetBuilder::new();
    for raw in patterns {
        for expanded in expand_glob_pattern(raw, is_exclude) {
            let glob = GlobBuilder::new(&expanded)
                .literal_separator(true)
                .build()
                .map_err(|e| SearchError::InvalidGlob(format!("{raw}: {e}")))?;
            builder.add(glob);
        }
    }
    let set = builder
        .build()
        .map_err(|e| SearchError::InvalidGlob(e.to_string()))?;
    Ok(Some(set))
}

fn expand_glob_pattern(raw: &str, is_exclude: bool) -> Vec<String> {
    let anchored = raw.starts_with('/');
    let pat = strip_dot_slash(raw).trim_start_matches('/');
    if pat.is_empty() {
        return Vec::new();
    }

    if let Some(dir) = pat.strip_suffix('/') {
        if !anchored && !dir.contains('/') {
            return vec![format!("**/{dir}/**")];
        }
        return vec![format!("{dir}/**")];
    }

    if !anchored && !pat.contains('/') {
        let mut out = vec![format!("**/{pat}")];
        if is_exclude && !has_glob_meta(pat) {
            out.push(format!("**/{pat}/**"));
        }
        return out;
    }

    let mut out = vec![pat.to_string()];
    if is_exclude && !has_glob_meta(pat) {
        out.push(format!("{pat}/**"));
    }
    out
}

fn dedup_paths(paths: &mut Vec<PathBuf>) {
    let mut seen = HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));
}

pub(crate) fn to_path_key(workspace_root: &Path, path: &Path) -> PathKey {
    let rel = path.strip_prefix(workspace_root).unwrap_or(path);
    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(os) => parts.push(os.to_string_lossy().into_owned()),
            Component::ParentDir => parts.push("..".to_string()),
            Component::RootDir | Component::Prefix(_) => {
                parts.push(comp.as_os_str().to_string_lossy().into_owned());
            }
        }
    }
    PathKey(parts.join("/"))
}
