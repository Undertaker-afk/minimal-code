use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

use ignore::WalkBuilder;
use mc_core::PathKey;

use crate::error::FsError;

const MAX_SYMLINK_DEPTH: usize = 32;

/// Controls whether paths outside the workspace root are permitted.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum AccessPolicy {
    /// Refuse any path escaping the workspace root (default).
    #[default]
    WorkspaceOnly,
    /// Allow canonicalised paths outside the workspace root.
    AllowExternal,
}

/// A validated, canonicalised path produced by [`crate::WorkspaceFs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPath {
    /// Workspace-relative `/`-separated path (or `/`‑separated absolute path if `in_workspace == false`).
    pub key: PathKey,
    /// Canonicalised (or existing-ancestor-canonicalised) OS path with `\\?\` stripped.
    pub abs_path: PathBuf,
    /// Whether this path resides inside the workspace root.
    pub in_workspace: bool,
}

/// Strip Windows verbatim prefixes (`\\?\` and `\\?\UNC\`).
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(unc_rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc_rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Convert a path to a `/`-separated string, stripping any Windows verbatim prefix.
pub fn to_slash_string(path: &Path) -> Result<String, FsError> {
    let stripped = strip_verbatim_prefix(path);
    let s = stripped.to_str().ok_or_else(|| FsError::InvalidPath {
        path: stripped.to_string_lossy().into_owned(),
        reason: "path is not valid UTF-8".to_owned(),
    })?;
    Ok(s.replace('\\', "/"))
}

/// Canonicalise an existing directory and strip any `\\?\` prefix.
pub(crate) fn canonicalise_root(root: &Path) -> Result<PathBuf, FsError> {
    let canon = fs::canonicalize(root).map_err(|source| FsError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let canon = strip_verbatim_prefix(&canon);
    let meta = fs::metadata(&canon).map_err(|source| FsError::Io {
        path: canon.clone(),
        source,
    })?;
    if !meta.is_dir() {
        return Err(FsError::InvalidRoot { path: canon });
    }
    Ok(canon)
}

/// Resolve a model-supplied path against `canonical_root` according to `policy`.
///
/// Works for both existing paths and non-existent target paths (e.g. new files to write).
/// Every existing component along the path is canonicalised so symlinks and Windows junctions
/// leaving the workspace root are caught even when trailing components do not yet exist.
pub(crate) fn resolve_path(canonical_root: &Path, raw: &str, policy: AccessPolicy) -> Result<ResolvedPath, FsError> {
    if raw.is_empty() {
        return Err(FsError::InvalidPath {
            path: raw.to_owned(),
            reason: "empty path".to_owned(),
        });
    }
    if raw.contains('\0') {
        return Err(FsError::InvalidPath {
            path: raw.to_owned(),
            reason: "path contains NUL byte".to_owned(),
        });
    }

    let cleaned_str = strip_raw_verbatim(raw);
    // Model-supplied paths mean the same thing on every OS: treat `\` as a
    // separator on Unix too (filenames containing a backslash are not supported).
    #[cfg(not(windows))]
    let cleaned_str = cleaned_str.replace('\\', "/");
    let candidate = Path::new(&cleaned_str);

    // Reject Windows device namespace paths like `\\.\NUL` or `\\.\pipe\foo`.
    for comp in candidate.components() {
        if let Component::Prefix(p) = comp
            && matches!(p.kind(), Prefix::DeviceNS(_))
        {
            return Err(FsError::NotRegularFile {
                path: PathBuf::from(raw),
            });
        }
    }

    let is_rooted = candidate.is_absolute() || candidate.has_root();
    let mut cur = if is_rooted {
        PathBuf::new()
    } else {
        canonical_root.to_path_buf()
    };

    let mut entered_workspace = !is_rooted;
    let mut nonexistent_depth: usize = 0;
    let mut rooted_drive_pending = is_rooted;

    for comp in candidate.components() {
        match comp {
            Component::Prefix(prefix) => {
                cur.push(prefix.as_os_str());
                rooted_drive_pending = true;
            }
            Component::RootDir => {
                if cfg!(windows) && !has_prefix(&cur) {
                    // Drive-relative rooted path like `/etc/passwd` on Windows: attach workspace drive.
                    if let Some(Component::Prefix(root_prefix)) = canonical_root.components().next() {
                        cur.push(root_prefix.as_os_str());
                    }
                }
                cur.push(comp.as_os_str());
                rooted_drive_pending = false;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if nonexistent_depth > 0 {
                    nonexistent_depth -= 1;
                    cur.pop();
                    continue;
                }
                if entered_workspace && cur == canonical_root && policy == AccessPolicy::WorkspaceOnly {
                    return Err(FsError::PathEscape { path: raw.to_owned() });
                }
                if !cur.pop() && policy == AccessPolicy::WorkspaceOnly {
                    return Err(FsError::PathEscape { path: raw.to_owned() });
                }
                if entered_workspace && policy == AccessPolicy::WorkspaceOnly && !is_within_root(&cur, canonical_root) {
                    return Err(FsError::PathEscape { path: raw.to_owned() });
                }
            }
            Component::Normal(seg) => {
                if rooted_drive_pending && cfg!(windows) {
                    // e.g. `C:foo.txt` (drive-relative without `\`) — ambiguous current dir on drive.
                    return Err(FsError::InvalidPath {
                        path: raw.to_owned(),
                        reason: "drive-relative path without root separator".to_owned(),
                    });
                }
                cur.push(seg);
                if nonexistent_depth > 0 {
                    nonexistent_depth += 1;
                } else {
                    match resolve_existing_step(&cur, canonical_root, raw, policy, entered_workspace)? {
                        StepResult::Exists(resolved) => {
                            cur = resolved;
                            if is_within_root(&cur, canonical_root) {
                                entered_workspace = true;
                            }
                        }
                        StepResult::Missing => nonexistent_depth = 1,
                    }
                }
            }
        }
    }

    if is_rooted && nonexistent_depth == 0 {
        // Canonicalise the root-only path (e.g. `/` or `C:\`) if no Normal components ran.
        if let StepResult::Exists(resolved) =
            resolve_existing_step(&cur, canonical_root, raw, policy, entered_workspace)?
        {
            cur = resolved;
        }
    }

    let in_workspace = is_within_root(&cur, canonical_root);
    if !in_workspace && policy == AccessPolicy::WorkspaceOnly {
        return Err(FsError::PathEscape { path: raw.to_owned() });
    }

    let key = if in_workspace {
        let rel = cur
            .strip_prefix(canonical_root)
            .map_err(|_| FsError::PathEscape { path: raw.to_owned() })?;
        PathKey(to_slash_string(rel)?)
    } else {
        PathKey(to_slash_string(&cur)?)
    };

    Ok(ResolvedPath {
        key,
        abs_path: cur,
        in_workspace,
    })
}

/// Resolve an existing regular file against `canonical_root`.
pub(crate) fn resolve_existing_file(
    canonical_root: &Path,
    raw: &str,
    policy: AccessPolicy,
) -> Result<ResolvedPath, FsError> {
    let resolved = resolve_path(canonical_root, raw, policy)?;
    ensure_regular_file(&resolved.abs_path, raw)?;
    Ok(resolved)
}

/// Verify that `abs_path` exists and is a regular file (never a directory, FIFO, socket, or device).
pub(crate) fn ensure_regular_file(abs_path: &Path, display_name: &str) -> Result<(), FsError> {
    let meta = match fs::metadata(abs_path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(FsError::NotFound {
                path: display_name.to_owned(),
            });
        }
        Err(source) => {
            return Err(FsError::Io {
                path: abs_path.to_path_buf(),
                source,
            });
        }
    };
    if !meta.file_type().is_file() {
        return Err(FsError::NotRegularFile {
            path: abs_path.to_path_buf(),
        });
    }
    Ok(())
}

/// Resolve a query path by exact workspace path first, or else by unique path-component suffix.
pub(crate) fn resolve_suffix(canonical_root: &Path, query: &str) -> Result<PathKey, FsError> {
    let normalized = normalize_suffix_query(query)?;

    // Reject explicit traversal or external absolute paths before walking the workspace.
    match resolve_existing_file(canonical_root, query, AccessPolicy::WorkspaceOnly) {
        Ok(resolved) => return Ok(resolved.key),
        Err(FsError::NotFound { .. }) => {}
        Err(e) => return Err(e),
    }

    let mut exact_matches = Vec::new();
    let mut ci_matches = Vec::new();

    let walker = WalkBuilder::new(canonical_root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();

    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let Some(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let path = strip_verbatim_prefix(entry.path());
        let Ok(rel) = path.strip_prefix(canonical_root) else {
            continue;
        };
        let Ok(rel_str) = to_slash_string(rel) else {
            continue;
        };
        if matches_path_suffix(&rel_str, &normalized, false) {
            exact_matches.push(PathKey(rel_str));
        } else if cfg!(windows) && matches_path_suffix(&rel_str, &normalized, true) {
            ci_matches.push(PathKey(rel_str));
        }
    }

    let mut candidates = if !exact_matches.is_empty() {
        exact_matches
    } else {
        ci_matches
    };
    candidates.sort();

    match candidates.len() {
        0 => Err(FsError::NotFound { path: query.to_owned() }),
        1 => Ok(candidates.into_iter().next().expect("len == 1")),
        _ => Err(FsError::Ambiguous {
            query: query.to_owned(),
            candidates,
        }),
    }
}

enum StepResult {
    Exists(PathBuf),
    Missing,
}

fn resolve_existing_step(
    cur: &Path,
    canonical_root: &Path,
    raw: &str,
    policy: AccessPolicy,
    entered_workspace: bool,
) -> Result<StepResult, FsError> {
    match fs::symlink_metadata(cur) {
        Ok(meta) => match fs::canonicalize(cur) {
            Ok(canon) => {
                let stripped = strip_verbatim_prefix(&canon);
                if entered_workspace
                    && policy == AccessPolicy::WorkspaceOnly
                    && !is_within_root(&stripped, canonical_root)
                {
                    return Err(FsError::PathEscape { path: raw.to_owned() });
                }
                Ok(StepResult::Exists(stripped))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && meta.file_type().is_symlink() => {
                // Dangling symlink: resolve its link target chain to ensure it does not point outside root.
                if policy == AccessPolicy::WorkspaceOnly && dangling_symlink_escapes(cur, canonical_root, 0)? {
                    return Err(FsError::PathEscape { path: raw.to_owned() });
                }
                Ok(StepResult::Missing)
            }
            Err(source) => Err(FsError::Io {
                path: cur.to_path_buf(),
                source,
            }),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(StepResult::Missing),
        Err(source) => Err(FsError::Io {
            path: cur.to_path_buf(),
            source,
        }),
    }
}

fn dangling_symlink_escapes(link_path: &Path, canonical_root: &Path, depth: usize) -> Result<bool, FsError> {
    if depth >= MAX_SYMLINK_DEPTH {
        return Ok(true);
    }
    let target = fs::read_link(link_path).map_err(|source| FsError::Io {
        path: link_path.to_path_buf(),
        source,
    })?;
    let target_stripped = strip_verbatim_prefix(&target);
    let combined = if target_stripped.is_absolute() || target_stripped.has_root() {
        target_stripped
    } else {
        link_path.parent().unwrap_or(canonical_root).join(&target_stripped)
    };

    // Walk up until an existing ancestor is found; check if that ancestor (or symlink chain) leaves root.
    let mut prefix = PathBuf::new();
    let mut missing = false;
    for comp in combined.components() {
        match comp {
            Component::Prefix(p) => prefix.push(p.as_os_str()),
            Component::RootDir => prefix.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !prefix.pop() || (!missing && !is_within_root(&prefix, canonical_root)) {
                    return Ok(true);
                }
            }
            Component::Normal(seg) => {
                prefix.push(seg);
                if !missing {
                    match fs::symlink_metadata(&prefix) {
                        Ok(m) => match fs::canonicalize(&prefix) {
                            Ok(c) => {
                                let s = strip_verbatim_prefix(&c);
                                if !is_within_root(&s, canonical_root) {
                                    return Ok(true);
                                }
                                prefix = s;
                            }
                            Err(e) if e.kind() == io::ErrorKind::NotFound && m.file_type().is_symlink() => {
                                if dangling_symlink_escapes(&prefix, canonical_root, depth + 1)? {
                                    return Ok(true);
                                }
                                missing = true;
                            }
                            Err(_) => return Ok(true),
                        },
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            missing = true;
                        }
                        Err(_) => return Ok(true),
                    }
                }
            }
        }
    }
    Ok(!is_within_root(&prefix, canonical_root))
}

fn is_within_root(path: &Path, canonical_root: &Path) -> bool {
    path.starts_with(canonical_root)
}

fn has_prefix(path: &Path) -> bool {
    matches!(path.components().next(), Some(Component::Prefix(_)))
}

fn strip_raw_verbatim(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    }
}

fn normalize_suffix_query(query: &str) -> Result<String, FsError> {
    if query.is_empty() {
        return Err(FsError::InvalidPath {
            path: query.to_owned(),
            reason: "empty suffix query".to_owned(),
        });
    }
    let replaced = query.replace('\\', "/");
    let trimmed = replaced.trim_start_matches("./").trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(FsError::InvalidPath {
            path: query.to_owned(),
            reason: "empty suffix query".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

fn matches_path_suffix(candidate: &str, suffix: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        let cand_lower = candidate.to_ascii_lowercase();
        let suf_lower = suffix.to_ascii_lowercase();
        cand_lower == suf_lower
            || (cand_lower.len() > suf_lower.len()
                && cand_lower.ends_with(&suf_lower)
                && cand_lower.as_bytes()[cand_lower.len() - suf_lower.len() - 1] == b'/')
    } else {
        candidate == suffix
            || (candidate.len() > suffix.len()
                && candidate.ends_with(suffix)
                && candidate.as_bytes()[candidate.len() - suffix.len() - 1] == b'/')
    }
}
