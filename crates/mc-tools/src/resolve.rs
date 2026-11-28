//! Resolve a read target: exact path, then a trailing selector, then a unique suffix.
//!
//! An exact hit on the full string wins, so a file named `a:1-2` is not parsed as a range.
//! A missing path is a unique suffix (`[resolved 'apply.rs' → '…']`), never a guess.

use std::fs;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use mc_core::PathKey;
use mc_fs::{AccessPolicy, FsError, WorkspaceFs, strip_verbatim_prefix, to_slash_string};

use crate::messages::{candidates, file_not_found, resolved_notice};
use crate::selector::{Selector, split_selector};

pub(crate) struct Target {
    pub node: Node,
    pub selector: Selector,
    pub notice: Option<String>,
}

pub(crate) enum Node {
    File { key: PathKey },
    Dir { key: PathKey, abs: PathBuf },
}

pub(crate) fn resolve_target(fs: &WorkspaceFs, raw: &str) -> Result<Target, String> {
    let spec = raw.trim();
    if spec.is_empty() {
        return Err(file_not_found(spec, ""));
    }
    if let Some(node) = probe(fs, spec)? {
        return Ok(Target {
            node,
            selector: Selector::Plain,
            notice: None,
        });
    }

    let splits = split_selector(spec);
    for (path, selector) in &splits {
        if let Some(node) = probe(fs, path)? {
            return Ok(Target {
                node,
                selector: selector.clone(),
                notice: None,
            });
        }
    }

    // Full string as a literal name (`docs/a:1-2` found via `a:1-2`) before a ranged suffix.
    if splits.is_empty() {
        return suffix_target(fs, spec, Selector::Plain);
    }
    match suffix_node(fs, spec) {
        Ok(Some(node)) => {
            let key = node_key(&node);
            return Ok(Target {
                notice: Some(resolved_notice(&display_query(spec), &key.0)),
                node,
                selector: Selector::Plain,
            });
        }
        Ok(None) => {}
        Err(msg) => return Err(msg),
    }

    let mut last_missing = spec.to_owned();
    for (path, selector) in splits {
        last_missing = path.clone();
        match suffix_node(fs, &path) {
            Ok(Some(node)) => {
                let key = node_key(&node);
                return Ok(Target {
                    notice: notice_for(&path, &key),
                    node,
                    selector,
                });
            }
            Ok(None) => {}
            Err(msg) => return Err(msg),
        }
    }
    Err(file_not_found(&last_missing, ""))
}

fn suffix_target(fs: &WorkspaceFs, query: &str, selector: Selector) -> Result<Target, String> {
    match suffix_node(fs, query)? {
        Some(node) => {
            let key = node_key(&node);
            Ok(Target {
                notice: notice_for(query, &key),
                node,
                selector,
            })
        }
        None => Err(file_not_found(query, "")),
    }
}

fn notice_for(query: &str, key: &PathKey) -> Option<String> {
    let shown = display_query(query);
    if shown == key.0 {
        None
    } else {
        Some(resolved_notice(&shown, &key.0))
    }
}

fn display_query(query: &str) -> String {
    let slash = query.trim().replace('\\', "/");
    slash.trim_start_matches("./").trim_matches('/').to_owned()
}

fn node_key(node: &Node) -> PathKey {
    match node {
        Node::File { key } | Node::Dir { key, .. } => key.clone(),
    }
}

/// `Ok(None)` — nothing matched. `Err` — ambiguous or a hard filesystem error.
fn suffix_node(fs: &WorkspaceFs, query: &str) -> Result<Option<Node>, String> {
    let file = match fs.resolve_suffix(query) {
        Ok(key) => Some(key),
        Err(FsError::NotFound { .. }) => None,
        Err(FsError::Ambiguous {
            query,
            candidates: found,
        }) => {
            return Err(ambiguous(&query, &found, &[]));
        }
        Err(err) => return Err(map_fs(&err)),
    };
    let dir = match directory_suffix(fs.root(), query) {
        Ok(found) => Some(found),
        Err(DirSuffix::NotFound) => None,
        Err(DirSuffix::Ambiguous(found)) => {
            let files = file.as_slice();
            return Err(ambiguous(query, files, &found));
        }
    };
    match (file, dir) {
        (Some(file), Some(dir)) => Err(ambiguous(
            query,
            std::slice::from_ref(&file),
            std::slice::from_ref(&dir),
        )),
        (Some(key), None) => Ok(Some(Node::File { key })),
        (None, Some(key)) => {
            let abs = directory_abs(fs, &key)?;
            Ok(Some(Node::Dir { key, abs }))
        }
        (None, None) => Ok(None),
    }
}

fn ambiguous(query: &str, files: &[PathKey], dirs: &[PathKey]) -> String {
    let mut keys: Vec<&str> = files.iter().map(|k| k.0.as_str()).collect();
    keys.extend(dirs.iter().map(|k| k.0.as_str()));
    keys.sort_unstable();
    keys.dedup();
    file_not_found(query, &candidates(&keys))
}

fn directory_abs(fs: &WorkspaceFs, key: &PathKey) -> Result<PathBuf, String> {
    let resolved = fs
        .resolve_path(&key.0, AccessPolicy::WorkspaceOnly)
        .map_err(|err| map_fs(&err))?;
    Ok(resolved.abs_path)
}

/// `Ok(Some)` file or directory, `Ok(None)` missing, `Err` for escape and I/O.
fn probe(fs: &WorkspaceFs, raw: &str) -> Result<Option<Node>, String> {
    let resolved = match fs.resolve_path(raw, AccessPolicy::WorkspaceOnly) {
        Ok(resolved) => resolved,
        // `file:2+1:raw` is a selector, but Windows reports the extra colon as an illegal
        // filename (os error 123) rather than "not found". Fall through to selector parsing.
        Err(FsError::Io { source, .. }) if name_cannot_exist(&source) => return Ok(None),
        Err(err) => return Err(map_fs(&err)),
    };
    match fs::metadata(&resolved.abs_path) {
        Ok(meta) if meta.is_dir() => Ok(Some(Node::Dir {
            key: resolved.key,
            abs: resolved.abs_path,
        })),
        Ok(meta) if meta.is_file() => Ok(Some(Node::File { key: resolved.key })),
        Ok(_) => Err(map_fs(&FsError::NotRegularFile {
            path: resolved.abs_path,
        })),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound || name_cannot_exist(&err) => Ok(None),
        Err(source) => Err(map_fs(&FsError::Io {
            path: resolved.abs_path,
            source,
        })),
    }
}

/// A path the operating system refuses to name. On Windows that includes selector
/// suffixes with a second colon (`:sym:apply`, `:all:2-3`, `:2+1:raw`).
fn name_cannot_exist(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::InvalidFilename || err.raw_os_error() == Some(123)
}

pub(crate) fn map_fs(err: &FsError) -> String {
    match err {
        FsError::NotFound { path } => file_not_found(path, ""),
        FsError::Ambiguous {
            query,
            candidates: found,
        } => {
            let keys: Vec<&str> = found.iter().map(|key| key.0.as_str()).collect();
            file_not_found(query, &candidates(&keys))
        }
        FsError::PathEscape { path } => file_not_found(path, " escapes the workspace"),
        other => other.to_string(),
    }
}

enum DirSuffix {
    NotFound,
    Ambiguous(Vec<PathKey>),
}

fn directory_suffix(root: &Path, query: &str) -> Result<PathKey, DirSuffix> {
    let query = display_query(query);
    if query.is_empty() {
        return Err(DirSuffix::NotFound);
    }
    let mut exact = Vec::new();
    let mut ci = Vec::new();
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .require_git(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .ignore(false)
        .parents(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git");
    for entry in builder.build() {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.depth() == 0 || !entry.file_type().is_some_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = strip_verbatim_prefix(entry.path());
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let Ok(rel_str) = to_slash_string(rel) else {
            continue;
        };
        if rel_str.is_empty() {
            continue;
        }
        if suffix_match(&rel_str, &query, false) {
            exact.push(PathKey(rel_str));
        } else if cfg!(windows) && suffix_match(&rel_str, &query, true) {
            ci.push(PathKey(rel_str));
        }
    }
    let mut found = if exact.is_empty() { ci } else { exact };
    found.sort();
    found.dedup();
    match found.len() {
        0 => Err(DirSuffix::NotFound),
        1 => Ok(found.remove(0)),
        _ => Err(DirSuffix::Ambiguous(found)),
    }
}

fn suffix_match(candidate: &str, suffix: &str, case_insensitive: bool) -> bool {
    let (candidate, suffix) = if case_insensitive {
        (candidate.to_ascii_lowercase(), suffix.to_ascii_lowercase())
    } else {
        (candidate.to_owned(), suffix.to_owned())
    };
    candidate == suffix
        || (candidate.len() > suffix.len()
            && candidate.ends_with(&suffix)
            && candidate.as_bytes()[candidate.len() - suffix.len() - 1] == b'/')
}
