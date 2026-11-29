//! Preflight conflict detection, workspace path constraints, atomic apply, and failure compensation.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use mc_core::PathKey;
use mc_fs::{AccessPolicy, AtomicWriteOptions, FsError, WorkspaceFs, atomic_write};
use mc_store::{Origin, Store};
use xxhash_rust::xxh3::xxh3_64;

use crate::contract::{ChangeKind, FileSnapshot, UndoChange};
use crate::error::{
    CompensationFailure, ConflictReason, InvalidChangeError, InvalidChangeReason, UndoConflict, UndoError,
};

/// Action performed on disk for a single undone change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UndoneAction {
    /// Removed a file created by `Added`.
    Deleted,
    /// Restored a `Modified` file to its pre-edit bytes.
    Restored,
    /// Recreated a `Deleted` file with its pre-delete bytes.
    Recreated,
    /// Restored a `Renamed` file back to `old_path` and removed `new_path`.
    RenamedBack,
}

/// One change that was successfully undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoneChange {
    pub call_id: String,
    pub kind: ChangeKind,
    pub action: UndoneAction,
    pub old_path: Option<PathKey>,
    pub new_path: Option<PathKey>,
}

/// Summary of a completed undo operation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoReport {
    /// Undone changes in the reverse chronological order they were applied.
    pub undone: Vec<UndoneChange>,
    /// Workspace paths whose contents were written/restored.
    pub restored_paths: Vec<PathKey>,
    /// Workspace paths that were removed from disk.
    pub removed_paths: Vec<PathKey>,
}

#[derive(Clone, Debug)]
struct DiskSlot {
    abs_path: PathBuf,
    initial_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
enum PlannedStep {
    DeleteAdded {
        call_id: String,
        path: PathKey,
        abs: PathBuf,
    },
    RestoreModified {
        call_id: String,
        path: PathKey,
        abs: PathBuf,
        before_bytes: Vec<u8>,
    },
    RecreateDeleted {
        call_id: String,
        path: PathKey,
        abs: PathBuf,
        before_bytes: Vec<u8>,
    },
    RestoreRenamed {
        call_id: String,
        old_path: PathKey,
        old_abs: PathBuf,
        new_path: PathKey,
        new_abs: PathBuf,
        before_bytes: Vec<u8>,
    },
}

/// Validated, conflict-free undo plan ready to apply against the workspace.
#[derive(Clone, Debug)]
pub struct UndoPlan {
    initial_disk: BTreeMap<PathKey, DiskSlot>,
    final_virtual: BTreeMap<PathKey, Option<Vec<u8>>>,
    steps: Vec<PlannedStep>,
    affected_paths: Vec<PathKey>,
}

impl UndoPlan {
    /// Number of individual change steps that will be undone.
    pub fn step_count(&self) -> usize {
        self.steps.len()
    }

    /// Sorted workspace-relative paths touched by this undo plan.
    pub fn affected_paths(&self) -> &[PathKey] {
        &self.affected_paths
    }
}

/// Preflights all `changes` for structural validity, workspace containment, protection rules,
/// and external-modification conflicts without modifying any files on disk.
///
/// `changes` must be ordered chronologically (oldest first); preflight simulates undoing them in
/// reverse order so sequential edits to the same file compose cleanly.
pub fn preflight(fs: &WorkspaceFs, changes: &[UndoChange]) -> Result<UndoPlan, UndoError> {
    if changes.is_empty() {
        return Ok(UndoPlan {
            initial_disk: BTreeMap::new(),
            final_virtual: BTreeMap::new(),
            steps: Vec::new(),
            affected_paths: Vec::new(),
        });
    }

    let validated = validate_all(fs, changes)?;

    let mut initial_disk: BTreeMap<PathKey, DiskSlot> = BTreeMap::new();
    let mut virtual_disk: HashMap<PathKey, Option<Vec<u8>>> = HashMap::new();
    let mut tainted_paths: HashSet<PathKey> = HashSet::new();
    let mut conflicts: Vec<UndoConflict> = Vec::new();
    let mut steps: Vec<PlannedStep> = Vec::with_capacity(validated.len());

    // Simulate and check in reverse chronological order across ALL changes so every conflict is reported.
    for item in validated.into_iter().rev() {
        match item {
            ValidatedChange::Added {
                call_id,
                new_path,
                after,
            } => {
                ensure_loaded(
                    &new_path,
                    &call_id,
                    &mut initial_disk,
                    &mut virtual_disk,
                    &mut tainted_paths,
                    &mut conflicts,
                )?;
                if tainted_paths.contains(&new_path.key) {
                    continue;
                }
                match virtual_disk.get(&new_path.key).and_then(Option::as_ref) {
                    None => {
                        conflicts.push(UndoConflict {
                            call_id,
                            path: new_path.key.0.clone(),
                            reason: ConflictReason::MissingOnDisk,
                        });
                        tainted_paths.insert(new_path.key);
                    }
                    Some(actual) if !after.matches_bytes(actual) => {
                        conflicts.push(modified_conflict(&call_id, &new_path.key, &after, actual));
                        tainted_paths.insert(new_path.key);
                    }
                    Some(_) => {
                        virtual_disk.insert(new_path.key.clone(), None);
                        steps.push(PlannedStep::DeleteAdded {
                            call_id,
                            path: new_path.key,
                            abs: new_path.abs_path,
                        });
                    }
                }
            }
            ValidatedChange::Modified {
                call_id,
                path,
                before,
                after,
            } => {
                ensure_loaded(
                    &path,
                    &call_id,
                    &mut initial_disk,
                    &mut virtual_disk,
                    &mut tainted_paths,
                    &mut conflicts,
                )?;
                if tainted_paths.contains(&path.key) {
                    continue;
                }
                match virtual_disk.get(&path.key).and_then(Option::as_ref) {
                    None => {
                        conflicts.push(UndoConflict {
                            call_id,
                            path: path.key.0.clone(),
                            reason: ConflictReason::MissingOnDisk,
                        });
                        tainted_paths.insert(path.key);
                    }
                    Some(actual) if !after.matches_bytes(actual) => {
                        conflicts.push(modified_conflict(&call_id, &path.key, &after, actual));
                        tainted_paths.insert(path.key);
                    }
                    Some(_) => {
                        virtual_disk.insert(path.key.clone(), Some(before.bytes.clone()));
                        steps.push(PlannedStep::RestoreModified {
                            call_id,
                            path: path.key,
                            abs: path.abs_path,
                            before_bytes: before.bytes,
                        });
                    }
                }
            }
            ValidatedChange::Deleted {
                call_id,
                old_path,
                before,
            } => {
                ensure_loaded(
                    &old_path,
                    &call_id,
                    &mut initial_disk,
                    &mut virtual_disk,
                    &mut tainted_paths,
                    &mut conflicts,
                )?;
                if tainted_paths.contains(&old_path.key) {
                    continue;
                }
                match virtual_disk.get(&old_path.key).and_then(Option::as_ref) {
                    Some(_) => {
                        conflicts.push(UndoConflict {
                            call_id,
                            path: old_path.key.0.clone(),
                            reason: ConflictReason::AlreadyExists,
                        });
                        tainted_paths.insert(old_path.key);
                    }
                    None => {
                        virtual_disk.insert(old_path.key.clone(), Some(before.bytes.clone()));
                        steps.push(PlannedStep::RecreateDeleted {
                            call_id,
                            path: old_path.key,
                            abs: old_path.abs_path,
                            before_bytes: before.bytes,
                        });
                    }
                }
            }
            ValidatedChange::Renamed {
                call_id,
                old_path,
                new_path,
                before,
                after,
            } => {
                ensure_loaded(
                    &new_path,
                    &call_id,
                    &mut initial_disk,
                    &mut virtual_disk,
                    &mut tainted_paths,
                    &mut conflicts,
                )?;
                ensure_loaded(
                    &old_path,
                    &call_id,
                    &mut initial_disk,
                    &mut virtual_disk,
                    &mut tainted_paths,
                    &mut conflicts,
                )?;
                let mut ok = true;
                if !tainted_paths.contains(&new_path.key) {
                    match virtual_disk.get(&new_path.key).and_then(Option::as_ref) {
                        None => {
                            conflicts.push(UndoConflict {
                                call_id: call_id.clone(),
                                path: new_path.key.0.clone(),
                                reason: ConflictReason::MissingOnDisk,
                            });
                            tainted_paths.insert(new_path.key.clone());
                            ok = false;
                        }
                        Some(actual) if !after.matches_bytes(actual) => {
                            conflicts.push(modified_conflict(&call_id, &new_path.key, &after, actual));
                            tainted_paths.insert(new_path.key.clone());
                            ok = false;
                        }
                        Some(_) => {}
                    }
                } else {
                    ok = false;
                }
                if !tainted_paths.contains(&old_path.key) {
                    if virtual_disk.get(&old_path.key).and_then(Option::as_ref).is_some() {
                        conflicts.push(UndoConflict {
                            call_id: call_id.clone(),
                            path: old_path.key.0.clone(),
                            reason: ConflictReason::AlreadyExists,
                        });
                        tainted_paths.insert(old_path.key.clone());
                        ok = false;
                    }
                } else {
                    ok = false;
                }
                if ok {
                    virtual_disk.insert(new_path.key.clone(), None);
                    virtual_disk.insert(old_path.key.clone(), Some(before.bytes.clone()));
                    steps.push(PlannedStep::RestoreRenamed {
                        call_id,
                        old_path: old_path.key,
                        old_abs: old_path.abs_path,
                        new_path: new_path.key,
                        new_abs: new_path.abs_path,
                        before_bytes: before.bytes,
                    });
                }
            }
        }
    }

    if !conflicts.is_empty() {
        return Err(UndoError::Conflicts(conflicts));
    }

    let final_virtual: BTreeMap<PathKey, Option<Vec<u8>>> = virtual_disk.into_iter().collect();
    let affected_paths = initial_disk.keys().cloned().collect();

    Ok(UndoPlan {
        initial_disk,
        final_virtual,
        steps,
        affected_paths,
    })
}

/// Preflights and atomically undoes all `changes`, compensating any partial failure.
pub fn undo_changes(fs: &WorkspaceFs, changes: &[UndoChange]) -> Result<UndoReport, UndoError> {
    let plan = preflight(fs, changes)?;
    let ops = RealDiskOps;
    apply_plan_with_ops(fs, &plan, &ops)
}

/// Preflights and undoes all `changes`, then records the reverted state in `store` as [`Origin::External`].
///
/// If preflight or apply fails, `store` is left untouched.
pub fn undo_changes_with_store(
    fs: &WorkspaceFs,
    store: &mut Store,
    changes: &[UndoChange],
) -> Result<UndoReport, UndoError> {
    let plan = preflight(fs, changes)?;
    let ops = RealDiskOps;
    let report = apply_plan_with_ops(fs, &plan, &ops)?;
    sync_store(store, &plan.final_virtual);
    Ok(report)
}

/// Undoes every change in `changes` whose `call_id` matches `call_id`.
pub fn undo_call(fs: &WorkspaceFs, call_id: &str, changes: &[UndoChange]) -> Result<UndoReport, UndoError> {
    let selected: Vec<UndoChange> = changes.iter().filter(|c| c.call_id == call_id).cloned().collect();
    undo_changes(fs, &selected)
}

/// Undoes every change in `changes` whose `call_id` matches `call_id`, updating `store` on success.
pub fn undo_call_with_store(
    fs: &WorkspaceFs,
    store: &mut Store,
    call_id: &str,
    changes: &[UndoChange],
) -> Result<UndoReport, UndoError> {
    let selected: Vec<UndoChange> = changes.iter().filter(|c| c.call_id == call_id).cloned().collect();
    undo_changes_with_store(fs, store, &selected)
}

#[derive(Clone, Debug)]
struct CheckedPath {
    key: PathKey,
    abs_path: PathBuf,
    is_symlink: bool,
}

enum ValidatedChange {
    Added {
        call_id: String,
        new_path: CheckedPath,
        after: FileSnapshot,
    },
    Modified {
        call_id: String,
        path: CheckedPath,
        before: FileSnapshot,
        after: FileSnapshot,
    },
    Deleted {
        call_id: String,
        old_path: CheckedPath,
        before: FileSnapshot,
    },
    Renamed {
        call_id: String,
        old_path: CheckedPath,
        new_path: CheckedPath,
        before: FileSnapshot,
        after: FileSnapshot,
    },
}

fn validate_all(fs: &WorkspaceFs, changes: &[UndoChange]) -> Result<Vec<ValidatedChange>, UndoError> {
    let mut errors = Vec::new();
    let mut validated = Vec::with_capacity(changes.len());

    for change in changes {
        match validate_one(fs, change) {
            Ok(item) => validated.push(item),
            Err(errs) => errors.extend(errs),
        }
    }

    if !errors.is_empty() {
        return Err(UndoError::InvalidChanges(errors));
    }
    Ok(validated)
}

fn validate_one(fs: &WorkspaceFs, change: &UndoChange) -> Result<ValidatedChange, Vec<InvalidChangeError>> {
    let mut errs = Vec::new();
    let call_id = &change.call_id;

    let check_snap =
        |snap: &FileSnapshot, role: &'static str, path: Option<&str>, errs: &mut Vec<InvalidChangeError>| {
            if !snap.verify_integrity() {
                errs.push(InvalidChangeError {
                    call_id: call_id.clone(),
                    path: path.map(str::to_owned),
                    reason: InvalidChangeReason::SnapshotIntegrity {
                        role,
                        expected_size: snap.size,
                        expected_hash64: snap.hash64,
                        actual_size: snap.bytes.len() as u64,
                        actual_hash64: xxh3_64(&snap.bytes),
                    },
                });
            }
        };

    match change.kind {
        ChangeKind::Added => {
            if change.old_path.is_some() || change.before.is_some() {
                errs.push(malformed(
                    call_id,
                    change.display_path(),
                    "Added change must not have old_path or before snapshot",
                ));
            }
            let new_checked = match change.new_path.as_deref() {
                Some(p) => resolve_checked_path(fs, call_id, p).map_err(|e| errs.push(e)).ok(),
                None => {
                    errs.push(malformed(call_id, None, "Added change requires new_path"));
                    None
                }
            };
            let after = match &change.after {
                Some(snap) => {
                    check_snap(snap, "after", change.new_path.as_deref(), &mut errs);
                    Some(snap.clone())
                }
                None => {
                    errs.push(malformed(
                        call_id,
                        change.new_path.as_deref(),
                        "Added change requires after snapshot",
                    ));
                    None
                }
            };
            if errs.is_empty()
                && let (Some(new_path), Some(after)) = (new_checked, after)
            {
                return Ok(ValidatedChange::Added {
                    call_id: call_id.clone(),
                    new_path,
                    after,
                });
            }
        }
        ChangeKind::Modified => {
            let new_checked = match change.new_path.as_deref() {
                Some(p) => resolve_checked_path(fs, call_id, p).map_err(|e| errs.push(e)).ok(),
                None => {
                    errs.push(malformed(
                        call_id,
                        change.old_path.as_deref(),
                        "Modified change requires new_path",
                    ));
                    None
                }
            };
            if let (Some(old_raw), Some(new_raw)) = (change.old_path.as_deref(), change.new_path.as_deref()) {
                match resolve_checked_path(fs, call_id, old_raw) {
                    Ok(old_checked) => {
                        if let Some(ref nc) = new_checked
                            && old_checked.key != nc.key
                        {
                            errs.push(malformed(
                                call_id,
                                Some(new_raw),
                                "Modified change has distinct old_path and new_path; use Renamed instead",
                            ));
                        }
                    }
                    Err(e) => errs.push(e),
                }
            }
            let before = match &change.before {
                Some(snap) => {
                    check_snap(snap, "before", change.display_path(), &mut errs);
                    Some(snap.clone())
                }
                None => {
                    errs.push(malformed(
                        call_id,
                        change.display_path(),
                        "Modified change requires before snapshot",
                    ));
                    None
                }
            };
            let after = match &change.after {
                Some(snap) => {
                    check_snap(snap, "after", change.display_path(), &mut errs);
                    Some(snap.clone())
                }
                None => {
                    errs.push(malformed(
                        call_id,
                        change.display_path(),
                        "Modified change requires after snapshot",
                    ));
                    None
                }
            };
            if errs.is_empty()
                && let (Some(path), Some(before), Some(after)) = (new_checked, before, after)
            {
                return Ok(ValidatedChange::Modified {
                    call_id: call_id.clone(),
                    path,
                    before,
                    after,
                });
            }
        }
        ChangeKind::Deleted => {
            if change.new_path.is_some() || change.after.is_some() {
                errs.push(malformed(
                    call_id,
                    change.display_path(),
                    "Deleted change must not have new_path or after snapshot",
                ));
            }
            let old_checked = match change.old_path.as_deref() {
                Some(p) => resolve_checked_path(fs, call_id, p).map_err(|e| errs.push(e)).ok(),
                None => {
                    errs.push(malformed(call_id, None, "Deleted change requires old_path"));
                    None
                }
            };
            let before = match &change.before {
                Some(snap) => {
                    check_snap(snap, "before", change.old_path.as_deref(), &mut errs);
                    Some(snap.clone())
                }
                None => {
                    errs.push(malformed(
                        call_id,
                        change.old_path.as_deref(),
                        "Deleted change requires before snapshot",
                    ));
                    None
                }
            };
            if errs.is_empty()
                && let (Some(old_path), Some(before)) = (old_checked, before)
            {
                return Ok(ValidatedChange::Deleted {
                    call_id: call_id.clone(),
                    old_path,
                    before,
                });
            }
        }
        ChangeKind::Renamed => {
            let old_checked = match change.old_path.as_deref() {
                Some(p) => resolve_checked_path(fs, call_id, p).map_err(|e| errs.push(e)).ok(),
                None => {
                    errs.push(malformed(
                        call_id,
                        change.display_path(),
                        "Renamed change requires old_path",
                    ));
                    None
                }
            };
            let new_checked = match change.new_path.as_deref() {
                Some(p) => resolve_checked_path(fs, call_id, p).map_err(|e| errs.push(e)).ok(),
                None => {
                    errs.push(malformed(
                        call_id,
                        change.display_path(),
                        "Renamed change requires new_path",
                    ));
                    None
                }
            };
            if let (Some(old_c), Some(new_c)) = (&old_checked, &new_checked)
                && old_c.key == new_c.key
            {
                errs.push(malformed(
                    call_id,
                    Some(&new_c.key.0),
                    "Renamed change must have distinct old_path and new_path",
                ));
            }
            let before = match &change.before {
                Some(snap) => {
                    check_snap(snap, "before", change.old_path.as_deref(), &mut errs);
                    Some(snap.clone())
                }
                None => {
                    errs.push(malformed(
                        call_id,
                        change.old_path.as_deref(),
                        "Renamed change requires before snapshot",
                    ));
                    None
                }
            };
            let after = match &change.after {
                Some(snap) => {
                    check_snap(snap, "after", change.new_path.as_deref(), &mut errs);
                    Some(snap.clone())
                }
                None => {
                    errs.push(malformed(
                        call_id,
                        change.new_path.as_deref(),
                        "Renamed change requires after snapshot",
                    ));
                    None
                }
            };
            if errs.is_empty()
                && let (Some(old_path), Some(new_path), Some(before), Some(after)) =
                    (old_checked, new_checked, before, after)
            {
                return Ok(ValidatedChange::Renamed {
                    call_id: call_id.clone(),
                    old_path,
                    new_path,
                    before,
                    after,
                });
            }
        }
    }

    Err(errs)
}

fn malformed(call_id: &str, path: Option<&str>, detail: &str) -> InvalidChangeError {
    InvalidChangeError {
        call_id: call_id.to_owned(),
        path: path.map(str::to_owned),
        reason: InvalidChangeReason::MalformedChange {
            detail: detail.to_owned(),
        },
    }
}

fn resolve_checked_path(fs: &WorkspaceFs, call_id: &str, raw: &str) -> Result<CheckedPath, InvalidChangeError> {
    if raw.ends_with('/') || raw.ends_with('\\') {
        return Err(InvalidChangeError {
            call_id: call_id.to_owned(),
            path: Some(raw.to_owned()),
            reason: InvalidChangeReason::InvalidPath {
                path: raw.to_owned(),
                detail: "target path cannot end with a directory separator".to_owned(),
            },
        });
    }

    let resolved = fs
        .resolve_path(raw, AccessPolicy::WorkspaceOnly)
        .map_err(|err| map_fs_invalid(call_id, raw, err))?;

    if resolved.key.0.is_empty() {
        return Err(InvalidChangeError {
            call_id: call_id.to_owned(),
            path: Some(raw.to_owned()),
            reason: InvalidChangeReason::InvalidPath {
                path: raw.to_owned(),
                detail: "path resolves to workspace root".to_owned(),
            },
        });
    }

    // Check leaf without following a leaf symlink so an in-workspace symlink cannot redirect writes.
    let (leaf_abs, leaf_key, is_symlink) = inspect_leaf_path(fs, call_id, raw, &resolved.key, &resolved.abs_path)?;

    fs.check_writable(&leaf_key)
        .map_err(|err| map_fs_invalid(call_id, &leaf_key.0, err))?;

    Ok(CheckedPath {
        key: leaf_key,
        abs_path: leaf_abs,
        is_symlink,
    })
}

fn inspect_leaf_path(
    fs: &WorkspaceFs,
    call_id: &str,
    raw: &str,
    resolved_key: &PathKey,
    resolved_abs: &Path,
) -> Result<(PathBuf, PathKey, bool), InvalidChangeError> {
    let normalized_raw = raw.replace('\\', "/");
    let raw_path = Path::new(&normalized_raw);
    let Some(leaf_name) = raw_path.file_name() else {
        return Err(InvalidChangeError {
            call_id: call_id.to_owned(),
            path: Some(raw.to_owned()),
            reason: InvalidChangeReason::InvalidPath {
                path: raw.to_owned(),
                detail: "missing file name".to_owned(),
            },
        });
    };

    // Determine un-canonicalized leaf under the canonicalized parent directory.
    let parent_raw = match raw_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
        _ => ".".to_owned(),
    };
    let parent_resolved = fs
        .resolve_path(&parent_raw, AccessPolicy::WorkspaceOnly)
        .map_err(|err| map_fs_invalid(call_id, raw, err))?;
    let candidate_abs = parent_resolved.abs_path.join(leaf_name);

    match fs::symlink_metadata(&candidate_abs) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let leaf_str = leaf_name.to_string_lossy();
            let key = if parent_resolved.key.0.is_empty() {
                PathKey(leaf_str.into_owned())
            } else {
                PathKey(format!("{}/{}", parent_resolved.key.0, leaf_str))
            };
            Ok((candidate_abs, key, true))
        }
        _ => {
            // Confirm parent components matched normal path resolution.
            let _ = Component::Normal(leaf_name);
            Ok((resolved_abs.to_path_buf(), resolved_key.clone(), false))
        }
    }
}

fn map_fs_invalid(call_id: &str, raw: &str, err: FsError) -> InvalidChangeError {
    let reason = match err {
        FsError::PathEscape { path } => InvalidChangeReason::PathEscape {
            path,
            detail: "outside workspace root".to_owned(),
        },
        FsError::Protected { path, reason } => InvalidChangeReason::Protected { path: path.0, reason },
        FsError::InvalidPath { path, reason } => InvalidChangeReason::InvalidPath { path, detail: reason },
        other => InvalidChangeReason::InvalidPath {
            path: raw.to_owned(),
            detail: other.to_string(),
        },
    };
    InvalidChangeError {
        call_id: call_id.to_owned(),
        path: Some(raw.to_owned()),
        reason,
    }
}

fn ensure_loaded(
    checked: &CheckedPath,
    call_id: &str,
    initial_disk: &mut BTreeMap<PathKey, DiskSlot>,
    virtual_disk: &mut HashMap<PathKey, Option<Vec<u8>>>,
    tainted_paths: &mut HashSet<PathKey>,
    conflicts: &mut Vec<UndoConflict>,
) -> Result<(), UndoError> {
    if initial_disk.contains_key(&checked.key) || tainted_paths.contains(&checked.key) {
        return Ok(());
    }

    if checked.is_symlink {
        conflicts.push(UndoConflict {
            call_id: call_id.to_owned(),
            path: checked.key.0.clone(),
            reason: ConflictReason::NotRegularFile,
        });
        tainted_paths.insert(checked.key.clone());
        return Ok(());
    }

    let initial_bytes = match fs::symlink_metadata(&checked.abs_path) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                conflicts.push(UndoConflict {
                    call_id: call_id.to_owned(),
                    path: checked.key.0.clone(),
                    reason: ConflictReason::NotRegularFile,
                });
                tainted_paths.insert(checked.key.clone());
                return Ok(());
            }
            let bytes = fs::read(&checked.abs_path).map_err(|source| UndoError::Io {
                path: checked.key.0.clone(),
                message: source.to_string(),
            })?;
            Some(bytes)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(UndoError::Io {
                path: checked.key.0.clone(),
                message: source.to_string(),
            });
        }
    };

    initial_disk.insert(
        checked.key.clone(),
        DiskSlot {
            abs_path: checked.abs_path.clone(),
            initial_bytes: initial_bytes.clone(),
        },
    );
    virtual_disk.insert(checked.key.clone(), initial_bytes);
    Ok(())
}

fn modified_conflict(call_id: &str, key: &PathKey, expected: &FileSnapshot, actual: &[u8]) -> UndoConflict {
    UndoConflict {
        call_id: call_id.to_owned(),
        path: key.0.clone(),
        reason: ConflictReason::ModifiedExternally {
            expected_size: expected.size,
            expected_hash64: expected.hash64,
            actual_size: actual.len() as u64,
            actual_hash64: xxh3_64(actual),
        },
    }
}

trait DiskOps {
    fn write_bytes(&self, abs: &Path, bytes: &[u8], opts: &AtomicWriteOptions) -> Result<(), String>;
    fn remove_file(&self, abs: &Path) -> Result<(), String>;
}

struct RealDiskOps;

impl DiskOps for RealDiskOps {
    fn write_bytes(&self, abs: &Path, bytes: &[u8], opts: &AtomicWriteOptions) -> Result<(), String> {
        atomic_write(abs, bytes, opts).map(|_| ()).map_err(|e| e.to_string())
    }

    fn remove_file(&self, abs: &Path) -> Result<(), String> {
        fs::remove_file(abs).map_err(|e| e.to_string())
    }
}

fn apply_plan_with_ops(fs: &WorkspaceFs, plan: &UndoPlan, ops: &dyn DiskOps) -> Result<UndoReport, UndoError> {
    let write_opts = &fs.config().atomic_write;
    let mut touched: Vec<PathKey> = Vec::new();
    let mut undone: Vec<UndoneChange> = Vec::with_capacity(plan.steps.len());

    let record_touch = |touched: &mut Vec<PathKey>, key: &PathKey| {
        if !touched.contains(key) {
            touched.push(key.clone());
        }
    };

    for step in &plan.steps {
        match step {
            PlannedStep::DeleteAdded { call_id, path, abs } => {
                record_touch(&mut touched, path);
                if let Err(message) = ops.remove_file(abs) {
                    let compensation_errors = compensate(&touched, &plan.initial_disk, ops, write_opts);
                    return Err(UndoError::ApplyFailed {
                        call_id: call_id.clone(),
                        path: path.0.clone(),
                        message,
                        compensated: compensation_errors.is_empty(),
                        compensation_errors,
                    });
                }
                undone.push(UndoneChange {
                    call_id: call_id.clone(),
                    kind: ChangeKind::Added,
                    action: UndoneAction::Deleted,
                    old_path: None,
                    new_path: Some(path.clone()),
                });
            }
            PlannedStep::RestoreModified {
                call_id,
                path,
                abs,
                before_bytes,
            } => {
                record_touch(&mut touched, path);
                if let Err(message) = ops.write_bytes(abs, before_bytes, write_opts) {
                    let compensation_errors = compensate(&touched, &plan.initial_disk, ops, write_opts);
                    return Err(UndoError::ApplyFailed {
                        call_id: call_id.clone(),
                        path: path.0.clone(),
                        message,
                        compensated: compensation_errors.is_empty(),
                        compensation_errors,
                    });
                }
                undone.push(UndoneChange {
                    call_id: call_id.clone(),
                    kind: ChangeKind::Modified,
                    action: UndoneAction::Restored,
                    old_path: Some(path.clone()),
                    new_path: Some(path.clone()),
                });
            }
            PlannedStep::RecreateDeleted {
                call_id,
                path,
                abs,
                before_bytes,
            } => {
                record_touch(&mut touched, path);
                if let Err(message) = ops.write_bytes(abs, before_bytes, write_opts) {
                    let compensation_errors = compensate(&touched, &plan.initial_disk, ops, write_opts);
                    return Err(UndoError::ApplyFailed {
                        call_id: call_id.clone(),
                        path: path.0.clone(),
                        message,
                        compensated: compensation_errors.is_empty(),
                        compensation_errors,
                    });
                }
                undone.push(UndoneChange {
                    call_id: call_id.clone(),
                    kind: ChangeKind::Deleted,
                    action: UndoneAction::Recreated,
                    old_path: Some(path.clone()),
                    new_path: None,
                });
            }
            PlannedStep::RestoreRenamed {
                call_id,
                old_path,
                old_abs,
                new_path,
                new_abs,
                before_bytes,
            } => {
                record_touch(&mut touched, old_path);
                if let Err(message) = ops.write_bytes(old_abs, before_bytes, write_opts) {
                    let compensation_errors = compensate(&touched, &plan.initial_disk, ops, write_opts);
                    return Err(UndoError::ApplyFailed {
                        call_id: call_id.clone(),
                        path: old_path.0.clone(),
                        message,
                        compensated: compensation_errors.is_empty(),
                        compensation_errors,
                    });
                }
                record_touch(&mut touched, new_path);
                if let Err(message) = ops.remove_file(new_abs) {
                    let compensation_errors = compensate(&touched, &plan.initial_disk, ops, write_opts);
                    return Err(UndoError::ApplyFailed {
                        call_id: call_id.clone(),
                        path: new_path.0.clone(),
                        message,
                        compensated: compensation_errors.is_empty(),
                        compensation_errors,
                    });
                }
                undone.push(UndoneChange {
                    call_id: call_id.clone(),
                    kind: ChangeKind::Renamed,
                    action: UndoneAction::RenamedBack,
                    old_path: Some(old_path.clone()),
                    new_path: Some(new_path.clone()),
                });
            }
        }
    }

    let mut restored_paths = BTreeSet::new();
    let mut removed_paths = BTreeSet::new();
    for (path, bytes) in &plan.final_virtual {
        match bytes {
            Some(_) => {
                restored_paths.insert(path.clone());
            }
            None => {
                removed_paths.insert(path.clone());
            }
        }
    }

    Ok(UndoReport {
        undone,
        restored_paths: restored_paths.into_iter().collect(),
        removed_paths: removed_paths.into_iter().collect(),
    })
}

fn compensate(
    touched: &[PathKey],
    initial_disk: &BTreeMap<PathKey, DiskSlot>,
    ops: &dyn DiskOps,
    write_opts: &AtomicWriteOptions,
) -> Vec<CompensationFailure> {
    let mut errors = Vec::new();
    for path in touched.iter().rev() {
        let Some(slot) = initial_disk.get(path) else {
            continue;
        };
        match &slot.initial_bytes {
            Some(bytes) => {
                if let Err(message) = ops.write_bytes(&slot.abs_path, bytes, write_opts) {
                    errors.push(CompensationFailure {
                        path: path.0.clone(),
                        message,
                    });
                }
            }
            None => {
                if let Ok(meta) = fs::symlink_metadata(&slot.abs_path)
                    && meta.file_type().is_file()
                    && let Err(message) = ops.remove_file(&slot.abs_path)
                {
                    errors.push(CompensationFailure {
                        path: path.0.clone(),
                        message,
                    });
                }
            }
        }
    }
    errors
}

fn sync_store(store: &mut Store, final_virtual: &BTreeMap<PathKey, Option<Vec<u8>>>) {
    for (path, bytes) in final_virtual {
        match bytes {
            None => store.remove_path(path),
            Some(raw) => {
                if store.record_bytes(path.clone(), raw, Origin::External).is_err() {
                    store.remove_path(path);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tempfile::TempDir;

    use super::*;

    struct FailingOps {
        fail_on_op: usize,
        fail_compensation: bool,
        op_count: AtomicUsize,
    }

    impl FailingOps {
        fn fail_at(op: usize) -> Self {
            Self {
                fail_on_op: op,
                fail_compensation: false,
                op_count: AtomicUsize::new(0),
            }
        }
    }

    impl DiskOps for FailingOps {
        fn write_bytes(&self, abs: &Path, bytes: &[u8], opts: &AtomicWriteOptions) -> Result<(), String> {
            let n = self.op_count.fetch_add(1, Ordering::SeqCst) + 1;
            if n == self.fail_on_op || (n > self.fail_on_op && self.fail_compensation) {
                return Err(format!("injected write failure at op {n}"));
            }
            RealDiskOps.write_bytes(abs, bytes, opts)
        }

        fn remove_file(&self, abs: &Path) -> Result<(), String> {
            let n = self.op_count.fetch_add(1, Ordering::SeqCst) + 1;
            if n == self.fail_on_op || (n > self.fail_on_op && self.fail_compensation) {
                return Err(format!("injected remove failure at op {n}"));
            }
            RealDiskOps.remove_file(abs)
        }
    }

    #[test]
    fn partial_failure_compensates_earlier_mutations_across_all_change_kinds() {
        let dir = TempDir::new().unwrap();
        let fs = WorkspaceFs::new(dir.path()).unwrap();

        // Initial workspace state before undo (after edits):
        // - created.txt: exists with b"new file\n" (was Added)
        // - edited.txt: exists with b"after\n" (was Modified from b"before\n")
        // - deleted.txt: missing (was Deleted from b"gone\n")
        // - dest.txt: exists with b"moved\n" (was Renamed from src.txt with b"orig\n")
        fs.write_file("created.txt", b"new file\n").unwrap();
        fs.write_file("edited.txt", b"after\n").unwrap();
        fs.write_file("dest.txt", b"moved\n").unwrap();

        let changes = vec![
            UndoChange::added("c1", "created.txt", FileSnapshot::from_bytes(b"new file\n")),
            UndoChange::modified(
                "c2",
                "edited.txt",
                FileSnapshot::from_bytes(b"before\n"),
                FileSnapshot::from_bytes(b"after\n"),
            ),
            UndoChange::deleted("c3", "deleted.txt", FileSnapshot::from_bytes(b"gone\n")),
            UndoChange::renamed(
                "c4",
                "src.txt",
                "dest.txt",
                FileSnapshot::from_bytes(b"orig\n"),
                FileSnapshot::from_bytes(b"moved\n"),
            ),
        ];

        // Reverse execution order:
        // op 1: write src.txt ("orig\n")
        // op 2: remove dest.txt
        // op 3: write deleted.txt ("gone\n")
        // op 4: write edited.txt ("before\n") -> inject failure here!
        let plan = preflight(&fs, &changes).unwrap();
        let ops = FailingOps::fail_at(4);
        let err = apply_plan_with_ops(&fs, &plan, &ops).unwrap_err();

        match err {
            UndoError::ApplyFailed {
                call_id,
                path,
                compensated,
                compensation_errors,
                ..
            } => {
                assert_eq!(call_id, "c2");
                assert_eq!(path, "edited.txt");
                assert!(compensated);
                assert!(compensation_errors.is_empty());
            }
            other => panic!("expected ApplyFailed, got {other:?}"),
        }

        // Everything must match pre-undo on-disk state byte-for-byte.
        assert_eq!(fs::read(dir.path().join("created.txt")).unwrap(), b"new file\n");
        assert_eq!(fs::read(dir.path().join("edited.txt")).unwrap(), b"after\n");
        assert!(!dir.path().join("deleted.txt").exists());
        assert!(!dir.path().join("src.txt").exists());
        assert_eq!(fs::read(dir.path().join("dest.txt")).unwrap(), b"moved\n");
    }

    #[test]
    fn partial_failure_inside_rename_remove_compensates_written_old_path() {
        let dir = TempDir::new().unwrap();
        let fs = WorkspaceFs::new(dir.path()).unwrap();
        fs.write_file("dest.txt", b"moved\n").unwrap();

        let changes = vec![UndoChange::renamed(
            "c1",
            "src.txt",
            "dest.txt",
            FileSnapshot::from_bytes(b"orig\n"),
            FileSnapshot::from_bytes(b"moved\n"),
        )];

        // op 1: write src.txt; op 2: remove dest.txt -> inject failure at op 2!
        let plan = preflight(&fs, &changes).unwrap();
        let ops = FailingOps::fail_at(2);
        let err = apply_plan_with_ops(&fs, &plan, &ops).unwrap_err();

        assert!(matches!(err, UndoError::ApplyFailed { compensated: true, .. }));
        assert!(!dir.path().join("src.txt").exists());
        assert_eq!(fs::read(dir.path().join("dest.txt")).unwrap(), b"moved\n");
    }

    #[test]
    fn compensation_continues_when_one_compensation_step_fails() {
        let dir = TempDir::new().unwrap();
        let fs = WorkspaceFs::new(dir.path()).unwrap();
        fs.write_file("a.txt", b"a-after\n").unwrap();
        fs.write_file("b.txt", b"b-after\n").unwrap();

        let changes = vec![
            UndoChange::modified(
                "c1",
                "a.txt",
                FileSnapshot::from_bytes(b"a-before\n"),
                FileSnapshot::from_bytes(b"a-after\n"),
            ),
            UndoChange::modified(
                "c2",
                "b.txt",
                FileSnapshot::from_bytes(b"b-before\n"),
                FileSnapshot::from_bytes(b"b-after\n"),
            ),
        ];

        let plan = preflight(&fs, &changes).unwrap();
        // Reverse order: op 1 writes b.txt, op 2 fails on a.txt, op 3 (compensate a.txt) fails,
        // op 4 (compensate b.txt) also fails. Both failures must be reported without aborting early.
        let ops = FailingOps {
            fail_on_op: 2,
            fail_compensation: true,
            op_count: AtomicUsize::new(0),
        };
        let err = apply_plan_with_ops(&fs, &plan, &ops).unwrap_err();
        match err {
            UndoError::ApplyFailed {
                compensated,
                compensation_errors,
                ..
            } => {
                assert!(!compensated);
                assert_eq!(compensation_errors.len(), 2);
            }
            other => panic!("expected ApplyFailed, got {other:?}"),
        }
    }
}
