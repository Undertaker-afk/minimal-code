//! Loading (path policy, protected/generated refusal, re-stat into the store), writing and rollback.

use std::path::{Path, PathBuf};

use mc_core::{ErrorKind, PathKey, Tag, VersionId};
use mc_fs::{AccessPolicy, FsError, GeneratedReason, ResolvedPath, WorkspaceFs};
use mc_store::{Eol, Normalized, Origin, RecordOutcome, Store};
use mc_syntax::Lang;

use crate::{EditError, EditOptions, FailKind, messages};

/// The file as it is on disk right now, recorded as the path's current version.
#[derive(Clone, Debug)]
pub(crate) struct Cur {
    pub id: VersionId,
    pub tag: Tag,
    pub lines: Vec<String>,
    pub eol: Eol,
    pub bom: bool,
    pub final_newline: bool,
    /// LF display text (for tree-sitter).
    pub lf: String,
    /// Exact on-disk bytes (for rollback).
    pub original: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(crate) enum Load {
    Existing(Box<Cur>),
    Missing { suggestion: String },
    Failed(EditError),
}

#[derive(Clone, Debug)]
pub(crate) struct FileSlot {
    pub key: PathKey,
    pub display: String,
    pub abs: PathBuf,
    pub lang: Option<Lang>,
    pub load: Load,
}

impl FileSlot {
    pub fn cur(&self) -> Option<&Cur> {
        match &self.load {
            Load::Existing(c) => Some(c),
            _ => None,
        }
    }
}

/// Resolve the model's path to its workspace key (the form shown back to the model).
pub(crate) fn resolve(fs: &WorkspaceFs, raw: &str, policy: AccessPolicy) -> Result<ResolvedPath, EditError> {
    fs.resolve_path(raw, policy).map_err(|e| path_error(raw, &e))
}

fn path_error(raw: &str, e: &FsError) -> EditError {
    match e {
        FsError::PathEscape { .. } => EditError::new(
            ErrorKind::Protected,
            Some(raw),
            messages::protected(raw, "outside the workspace"),
        ),
        // An OS error while resolving (e.g. ENOTDIR when a parent is a file on Unix)
        // is the same failure Windows reports at write time: classify it alike.
        FsError::Io { source, .. } => EditError::new(
            ErrorKind::WriteFailed,
            Some(raw),
            messages::write_failed(raw, &source.to_string()),
        ),
        other => EditError::new(
            FailKind::Unsupported,
            Some(raw),
            messages::unsupported(raw, &other.to_string()),
        ),
    }
}

/// Load one path: refusals first, then read and record the on-disk state as the current version.
pub(crate) fn load(fs: &WorkspaceFs, store: &mut Store, raw: &str, opts: &EditOptions) -> FileSlot {
    let resolved = match resolve(fs, raw, opts.policy) {
        Ok(r) => r,
        Err(e) => {
            return FileSlot {
                key: PathKey(raw.to_owned()),
                display: raw.to_owned(),
                abs: PathBuf::from(raw),
                lang: None,
                load: Load::Failed(e),
            };
        }
    };
    let key = resolved.key.clone();
    let display = key.0.clone();
    let lang = Lang::from_path(&display);
    let slot = |load| FileSlot {
        key: key.clone(),
        display: display.clone(),
        abs: resolved.abs_path.clone(),
        lang,
        load,
    };
    if let Some(reason) = fs.is_protected(&key) {
        let reason = reason.to_owned();
        return slot(Load::Failed(EditError::new(
            ErrorKind::Protected,
            Some(&display),
            messages::protected(&display, &reason),
        )));
    }
    if !resolved.abs_path.exists() {
        return slot(Load::Missing {
            suggestion: suggestion(fs, &key),
        });
    }
    let read = match fs.read_file_with_policy(&display, opts.policy) {
        Ok(r) => r,
        Err(FsError::NotFound { .. }) => {
            return slot(Load::Missing {
                suggestion: suggestion(fs, &key),
            });
        }
        Err(FsError::Io { source, .. }) => {
            return slot(Load::Failed(EditError::new(
                FailKind::Io,
                Some(&display),
                messages::io(&display, &source.to_string()),
            )));
        }
        Err(e) => return slot(Load::Failed(path_error(&display, &e))),
    };
    if opts.block_generated
        && let Ok(Some(reason)) = fs.detect_generated(&display)
    {
        return slot(Load::Failed(EditError::new(
            ErrorKind::Protected,
            Some(&display),
            messages::protected(&display, &generated_reason(&reason)),
        )));
    }
    let mut original = Vec::with_capacity(read.text.len() + 3);
    if read.bom {
        original.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    original.extend_from_slice(read.text.as_bytes());
    let mut norm = Normalized::from_text(&read.text);
    norm.bom = read.bom;
    let outcome = store.record_normalized(key.clone(), &norm, Origin::External, read.meta.size);
    let (id, tag) = match outcome {
        RecordOutcome::Stored { id, tag } | RecordOutcome::Unchanged { id, tag } => (id, tag),
        RecordOutcome::TagOnly { .. } | RecordOutcome::Untagged => {
            return slot(Load::Failed(EditError::new(
                FailKind::Unsupported,
                Some(&display),
                messages::unsupported(&display, "too large to edit by line; use replace or write"),
            )));
        }
    };
    let lf = norm.lf_text();
    slot(Load::Existing(Box::new(Cur {
        id,
        tag,
        lines: norm.lines,
        eol: norm.eol,
        bom: norm.bom,
        final_newline: norm.final_newline,
        lf,
        original,
    })))
}

fn suggestion(fs: &WorkspaceFs, key: &PathKey) -> String {
    let name = key.0.rsplit('/').next().unwrap_or(&key.0);
    if name.is_empty() {
        return String::new();
    }
    match fs.resolve_suffix(name) {
        Ok(found) if found != *key => format!(" (did you mean {found}?)"),
        _ => String::new(),
    }
}

fn generated_reason(reason: &GeneratedReason) -> String {
    match reason {
        GeneratedReason::Lockfile { .. } => "a generated lockfile".to_owned(),
        GeneratedReason::Glob { pattern } => format!("generated (matches {pattern})"),
        GeneratedReason::ContentMarker { marker, line } => format!("generated (\"{marker}\" on line {line})"),
    }
}

/// A completed write step, kept so a later failure can undo it.
pub(crate) enum Done {
    Wrote { abs: PathBuf, original: Option<Vec<u8>> },
    Removed { abs: PathBuf, original: Vec<u8> },
}

/// Best-effort undo, newest first.
pub(crate) fn rollback(fs: &WorkspaceFs, done: Vec<Done>) {
    let opts = &fs.config().atomic_write;
    for step in done.into_iter().rev() {
        match step {
            Done::Wrote {
                abs,
                original: Some(bytes),
            }
            | Done::Removed { abs, original: bytes } => {
                let _ = mc_fs::atomic_write(&abs, &bytes, opts);
            }
            Done::Wrote { abs, original: None } => {
                let _ = std::fs::remove_file(&abs);
            }
        }
    }
}

pub(crate) fn write(fs: &WorkspaceFs, key: &PathKey, bytes: &[u8], policy: AccessPolicy) -> Result<(), String> {
    fs.write_file_with_policy(&key.0, bytes, policy)
        .map(|_| ())
        .map_err(|e| match e {
            FsError::Io { source, .. } => source.to_string(),
            other => other.to_string(),
        })
}

pub(crate) fn remove(abs: &Path) -> Result<(), String> {
    std::fs::remove_file(abs).map_err(|e| e.to_string())
}
