//! Turn a successful `edit` or `write` into one [`UncommittedChange`] per file.
//!
//! Shell output is never recorded here. A failed call leaves the log unchanged.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use mc_changes::{CaptureRequest, ChangeKind, ChangeLog, FileSnapshot, capture};
use mc_core::PathKey;
use mc_edit::{FileChange, WrittenFile};
use mc_fs::{AccessPolicy, WorkspaceFs};
use mc_store::Store;

pub(crate) fn lock(changes: &Mutex<ChangeLog>) -> MutexGuard<'_, ChangeLog> {
    changes.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) struct PreparedWrite {
    key: PathKey,
    abs: PathBuf,
    before: Option<Vec<u8>>,
    before_tag: Option<mc_core::Tag>,
    before_version: Option<mc_core::VersionId>,
}

impl PreparedWrite {
    pub(crate) fn key(&self) -> &PathKey {
        &self.key
    }
}

/// Reads the pre-write bytes. `None` means the path cannot be snapshotted, so a
/// later success must not invent an added-file record.
pub(crate) fn prepare_write(fs: &WorkspaceFs, store: &Store, raw: &str) -> Option<PreparedWrite> {
    let resolved = fs.resolve_path(raw, AccessPolicy::WorkspaceOnly).ok()?;
    let before = match std::fs::read(&resolved.abs_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    let current = store.current(&resolved.key);
    Some(PreparedWrite {
        key: resolved.key,
        abs: resolved.abs_path,
        before_tag: current.map(|version| version.snap.tag),
        before_version: current.map(|version| version.id),
        before,
    })
}

pub(crate) fn record_write(store: &Store, changes: &Mutex<ChangeLog>, call_id: &str, prepared: &PreparedWrite) {
    let Ok(after_bytes) = std::fs::read(&prepared.abs) else {
        return;
    };
    let current = store.current(&prepared.key);
    let path = prepared.key.0.clone();
    let kind = if prepared.before.is_some() {
        ChangeKind::Modified
    } else {
        ChangeKind::Added
    };
    let before = prepared
        .before
        .clone()
        .map(|bytes| FileSnapshot::from_bytes(bytes, prepared.before_tag, prepared.before_version));
    let after = Some(FileSnapshot::from_bytes(
        after_bytes,
        current.map(|version| version.snap.tag),
        current.map(|version| version.id),
    ));
    let old = if kind == ChangeKind::Modified {
        Some(path.clone())
    } else {
        None
    };
    let request = CaptureRequest::new(call_id, "write", kind)
        .paths(old, Some(path))
        .snapshots(before, after);
    if let Ok(change) = capture(request) {
        lock(changes).record(change);
    }
}

pub(crate) fn record_edit(changes: &Mutex<ChangeLog>, call_id: &str, file: &WrittenFile) {
    let (kind, old, new) = match &file.change {
        FileChange::Created => (ChangeKind::Added, None, Some(file.path.0.clone())),
        FileChange::Modified => (
            ChangeKind::Modified,
            Some(file.path.0.clone()),
            Some(file.path.0.clone()),
        ),
        FileChange::Removed => (ChangeKind::Deleted, Some(file.path.0.clone()), None),
        FileChange::Moved { from } => (ChangeKind::Renamed, Some(from.0.clone()), Some(file.path.0.clone())),
    };
    let before = file
        .before_bytes
        .clone()
        .map(|bytes| FileSnapshot::from_bytes(bytes, file.before_tag, file.before_version));
    let after = file
        .after_bytes
        .clone()
        .map(|bytes| FileSnapshot::from_bytes(bytes, file.tag, file.version));
    let request = CaptureRequest::new(call_id, "edit", kind)
        .paths(old, new)
        .snapshots(before, after);
    if let Ok(change) = capture(request) {
        lock(changes).record(change);
    }
}
