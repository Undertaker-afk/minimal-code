//! Restore uncommitted `edit` and `write` effects through [`mc_undo`].
//!
//! The changelog record is removed only after a successful restore. A conflict,
//! a validation failure or an apply failure leaves both the files that failed
//! preflight and the projection as they were. `mc-undo` itself writes nothing
//! when any selected path conflicts.

use std::fmt;
use std::path::Path;
use std::sync::Mutex;

use mc_changes::{ChangeKind, ChangeLog, UncommittedChange, workspace_relative};
use mc_fs::WorkspaceFs;

use crate::capture;
use crate::session::RunId;

pub use mc_undo::ConflictReason;

/// One file a successful undo put back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoneChange {
    pub call_id: String,
    pub kind: ChangeKind,
    pub action: UndoneAction,
    /// Workspace-relative `/` path before the original edit. `None` for an added file.
    pub old_path: Option<String>,
    /// Workspace-relative `/` path after the original edit. `None` for a deleted file.
    pub new_path: Option<String>,
}

/// What undo did to one file on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UndoneAction {
    /// Removed a file the call had added.
    Deleted,
    /// Wrote the pre-edit bytes back over a modified file.
    Restored,
    /// Recreated a file the call had deleted.
    Recreated,
    /// Moved a renamed file back to `old_path` and removed `new_path`.
    RenamedBack,
}

/// Files an undo restored. Order matches `mc-undo`: reverse apply order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoReport {
    pub undone: Vec<UndoneChange>,
    /// Workspace-relative `/` paths whose bytes were written.
    pub restored_paths: Vec<String>,
    /// Workspace-relative `/` paths removed from disk.
    pub removed_paths: Vec<String>,
}

/// One path whose on-disk bytes did not match the recorded post-edit snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoConflict {
    pub call_id: String,
    /// Workspace-relative `/` path `mc-undo` refused.
    pub path: String,
    pub reason: ConflictReason,
}

impl fmt::Display for UndoConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (call {}): {}", self.path, self.call_id, self.reason)
    }
}

/// Why [`crate::Session::undo_call`] or [`crate::Session::undo_path`] restored nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoFailure {
    /// A prompt is in flight. Undo would race that run's writes.
    RunInFlight { run: RunId },
    /// The session has been shut down.
    Closed,
    /// The projection has no record for this call. Nothing was restored.
    UnknownCall { call_id: String },
    /// The call is present, but no record has this workspace-relative path.
    UnknownPath { call_id: String, path: String },
    /// Preflight refused the batch. No selected file was written or removed,
    /// and the projection is unchanged.
    Conflict { conflicts: Vec<UndoConflict> },
    /// The workspace could not be opened, or restore failed after preflight.
    /// The projection is unchanged. When apply fails, `mc-undo` compensates
    /// paths it already wrote.
    Restore { message: String },
}

impl fmt::Display for UndoFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RunInFlight { run } => {
                write!(f, "a run is in flight ({run}); undo waits until it finishes")
            }
            Self::Closed => f.write_str("the session is closed"),
            Self::UnknownCall { call_id } => {
                write!(f, "no uncommitted change has call id `{call_id}`")
            }
            Self::UnknownPath { call_id, path } => {
                write!(f, "call `{call_id}` has no uncommitted change for `{path}`")
            }
            Self::Conflict { conflicts } => {
                write!(f, "undo conflicts (nothing restored): ")?;
                for (index, conflict) in conflicts.iter().enumerate() {
                    if index > 0 {
                        f.write_str("; ")?;
                    }
                    write!(f, "{conflict}")?;
                }
                Ok(())
            }
            Self::Restore { message } => write!(f, "undo did not restore files: {message}"),
        }
    }
}

impl std::error::Error for UndoFailure {}

/// Restores `call_id`, or one of its paths, then drops those records.
///
/// `path` is workspace-relative. `\` and `/` name the same record.
/// The session holds its state lock across this call so a run cannot start
/// while files are in motion.
pub(crate) fn restore(
    changes: &Mutex<ChangeLog>,
    root: &Path,
    call_id: &str,
    path: Option<&str>,
) -> Result<UndoReport, UndoFailure> {
    let selected = {
        let log = capture::lock(changes);
        select(&log, call_id, path)?
    };
    let mapped: Vec<mc_undo::UndoChange> = selected.iter().map(to_undo_change).collect();
    let fs = WorkspaceFs::new(root).map_err(|error| UndoFailure::Restore {
        message: error.to_string(),
    })?;
    let report = match mc_undo::undo_changes(&fs, &mapped) {
        Ok(report) => report,
        Err(mc_undo::UndoError::Conflicts(conflicts)) => {
            return Err(UndoFailure::Conflict {
                conflicts: conflicts.into_iter().map(to_conflict).collect(),
            });
        }
        Err(error) => {
            return Err(UndoFailure::Restore {
                message: error.to_string(),
            });
        }
    };
    {
        let mut log = capture::lock(changes);
        match path {
            None => {
                log.rollback_call(call_id);
            }
            Some(path) => while log.rollback_path(call_id, path).is_some() {},
        }
    }
    Ok(from_report(report))
}

fn select(log: &ChangeLog, call_id: &str, path: Option<&str>) -> Result<Vec<UncommittedChange>, UndoFailure> {
    let for_call: Vec<UncommittedChange> = log
        .project()
        .into_iter()
        .filter(|change| change.call_id == call_id)
        .collect();
    if for_call.is_empty() {
        return Err(UndoFailure::UnknownCall {
            call_id: call_id.to_owned(),
        });
    }
    let Some(path) = path else {
        return Ok(for_call);
    };
    let Ok(relative) = workspace_relative(path) else {
        return Err(UndoFailure::UnknownPath {
            call_id: call_id.to_owned(),
            path: path.to_owned(),
        });
    };
    let hits: Vec<UncommittedChange> = for_call
        .into_iter()
        .filter(|change| {
            change.old_path.as_deref() == Some(relative.as_str())
                || change.new_path.as_deref() == Some(relative.as_str())
        })
        .collect();
    if hits.is_empty() {
        return Err(UndoFailure::UnknownPath {
            call_id: call_id.to_owned(),
            path: relative,
        });
    }
    Ok(hits)
}

fn to_undo_snapshot(snapshot: &mc_changes::FileSnapshot) -> mc_undo::FileSnapshot {
    mc_undo::FileSnapshot {
        bytes: snapshot.bytes.clone(),
        size: snapshot.size,
        hash64: snapshot.hash64,
        tag: snapshot.tag,
        version: snapshot.version,
    }
}

fn to_undo_change(change: &UncommittedChange) -> mc_undo::UndoChange {
    mc_undo::UndoChange {
        call_id: change.call_id.clone(),
        kind: match change.kind {
            ChangeKind::Added => mc_undo::ChangeKind::Added,
            ChangeKind::Modified => mc_undo::ChangeKind::Modified,
            ChangeKind::Deleted => mc_undo::ChangeKind::Deleted,
            ChangeKind::Renamed => mc_undo::ChangeKind::Renamed,
        },
        old_path: change.old_path.clone(),
        new_path: change.new_path.clone(),
        before: change.before.as_ref().map(to_undo_snapshot),
        after: change.after.as_ref().map(to_undo_snapshot),
    }
}

fn from_kind(kind: mc_undo::ChangeKind) -> ChangeKind {
    match kind {
        mc_undo::ChangeKind::Added => ChangeKind::Added,
        mc_undo::ChangeKind::Modified => ChangeKind::Modified,
        mc_undo::ChangeKind::Deleted => ChangeKind::Deleted,
        mc_undo::ChangeKind::Renamed => ChangeKind::Renamed,
    }
}

fn from_action(action: mc_undo::UndoneAction) -> UndoneAction {
    match action {
        mc_undo::UndoneAction::Deleted => UndoneAction::Deleted,
        mc_undo::UndoneAction::Restored => UndoneAction::Restored,
        mc_undo::UndoneAction::Recreated => UndoneAction::Recreated,
        mc_undo::UndoneAction::RenamedBack => UndoneAction::RenamedBack,
    }
}

fn from_report(report: mc_undo::UndoReport) -> UndoReport {
    UndoReport {
        undone: report
            .undone
            .into_iter()
            .map(|change| UndoneChange {
                call_id: change.call_id,
                kind: from_kind(change.kind),
                action: from_action(change.action),
                old_path: change.old_path.map(|path| path.0),
                new_path: change.new_path.map(|path| path.0),
            })
            .collect(),
        restored_paths: report.restored_paths.into_iter().map(|path| path.0).collect(),
        removed_paths: report.removed_paths.into_iter().map(|path| path.0).collect(),
    }
}

fn to_conflict(conflict: mc_undo::UndoConflict) -> UndoConflict {
    UndoConflict {
        call_id: conflict.call_id,
        path: conflict.path,
        reason: conflict.reason,
    }
}
