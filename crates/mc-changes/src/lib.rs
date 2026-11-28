//! Typed uncommitted changes for successful `edit` and `write` calls.
//!
//! This crate owns capture and projection. It does not restore files. `mc-undo`
//! reads [`FileSnapshot`], [`ChangeKind`], `call_id`, `old_path`, `new_path`,
//! `before` and `after`. The patch fields are a bounded view for the UI.
//!
//! A missing side is `None` (`before` on create, `after` on delete). Present
//! snapshots hold the exact on-disk bytes, including a BOM, mixed newlines and
//! a final newline. `hash64` is `xxh3_64` over those bytes, the same function
//! as `mc_fs::FileMeta::hash64`. Paths are workspace-relative and use `/`.
//!
//! Failed calls and shell (`run`) effects are not records of this crate. A
//! caller drops a committed projection with [`ChangeLog::rollback_call`] or
//! [`ChangeLog::rollback_path`]. Those methods do not touch the filesystem.

mod diff;

use std::fmt;

use mc_core::{Tag, VersionId};
use xxhash_rust::xxh3::xxh3_64;

use crate::diff::project_patch;

/// Why a unified diff was shortened or left empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PatchTruncationReason {
    MaxLinesPerFile,
    MaxBytesPerFile,
    /// At least one side is not UTF-8. The snapshots are still exact.
    NotUtf8,
}

/// Per-file change class. Variant names match `mc_review::FileChangeKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// Exact bytes of one side of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSnapshot {
    pub bytes: Vec<u8>,
    pub size: u64,
    pub hash64: u64,
    pub tag: Option<Tag>,
    pub version: Option<VersionId>,
}

impl FileSnapshot {
    /// Builds a snapshot from exact on-disk bytes. `size` and `hash64` are derived.
    pub fn from_bytes(bytes: Vec<u8>, tag: Option<Tag>, version: Option<VersionId>) -> Self {
        let size = bytes.len() as u64;
        let hash64 = xxh3_64(&bytes);
        Self {
            bytes,
            size,
            hash64,
            tag,
            version,
        }
    }
}

/// Bounds for the unified-diff projection. Defaults match the desktop diff card
/// (400 lines, 48_000 bytes) with three lines of context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeLimits {
    pub max_patch_lines: usize,
    pub max_patch_bytes: usize,
    pub context_lines: u32,
}

impl Default for ChangeLimits {
    fn default() -> Self {
        Self {
            max_patch_lines: 400,
            max_patch_bytes: 48_000,
            context_lines: 3,
        }
    }
}

/// One successful file effect of an `edit` or `write` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UncommittedChange {
    /// Provider tool-call id (`ToolCtx::call_id`, `AgentEvent::ToolResult.id`).
    pub call_id: String,
    /// `edit` or `write`. Not required to restore the file.
    pub tool: String,
    pub kind: ChangeKind,
    /// Workspace-relative `/` path. `None` for [`ChangeKind::Added`].
    pub old_path: Option<String>,
    /// Workspace-relative `/` path. `None` for [`ChangeKind::Deleted`].
    /// Equal to `old_path` for [`ChangeKind::Modified`].
    pub new_path: Option<String>,
    /// `None` for [`ChangeKind::Added`].
    pub before: Option<FileSnapshot>,
    /// `None` for [`ChangeKind::Deleted`].
    pub after: Option<FileSnapshot>,
    /// Bounded unified diff (`---` / `+++` / `@@`). Empty when the bytes are not UTF-8.
    pub patch: String,
    pub patch_bytes: usize,
    pub patch_lines: usize,
    /// Line additions in the full diff, including lines omitted from `patch`.
    pub added_lines: usize,
    /// Line deletions in the full diff, including lines omitted from `patch`.
    pub removed_lines: usize,
    pub truncated: bool,
    pub truncation_reason: Option<PatchTruncationReason>,
}

/// Inputs for [`capture`]. Paths may use `\` and are normalised to `/`.
#[derive(Clone, Debug)]
pub struct CaptureRequest {
    pub call_id: String,
    pub tool: String,
    pub kind: ChangeKind,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub before: Option<FileSnapshot>,
    pub after: Option<FileSnapshot>,
    pub limits: ChangeLimits,
}

impl CaptureRequest {
    pub fn new(call_id: impl Into<String>, tool: impl Into<String>, kind: ChangeKind) -> Self {
        Self {
            call_id: call_id.into(),
            tool: tool.into(),
            kind,
            old_path: None,
            new_path: None,
            before: None,
            after: None,
            limits: ChangeLimits::default(),
        }
    }

    pub fn paths(mut self, old_path: Option<String>, new_path: Option<String>) -> Self {
        self.old_path = old_path;
        self.new_path = new_path;
        self
    }

    pub fn snapshots(mut self, before: Option<FileSnapshot>, after: Option<FileSnapshot>) -> Self {
        self.before = before;
        self.after = after;
        self
    }

    pub fn limits(mut self, limits: ChangeLimits) -> Self {
        self.limits = limits;
        self
    }
}

/// Why a change was refused instead of projected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    EmptyCallId,
    EmptyTool,
    Path(String),
    Snapshot(String),
    Shape(String),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyCallId => f.write_str("call id is empty"),
            Self::EmptyTool => f.write_str("tool name is empty"),
            Self::Path(message) => write!(f, "path: {message}"),
            Self::Snapshot(message) => write!(f, "snapshot: {message}"),
            Self::Shape(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CaptureError {}

/// Normalises a workspace-relative path to `/` separators.
pub fn workspace_relative(raw: &str) -> Result<String, CaptureError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CaptureError::Path("empty path".into()));
    }
    let slash = trimmed.replace('\\', "/");
    if slash.starts_with('/') {
        return Err(CaptureError::Path(format!("absolute path `{raw}`")));
    }
    let bytes = slash.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Err(CaptureError::Path(format!("absolute path `{raw}`")));
    }
    let mut parts = Vec::new();
    for part in slash.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(CaptureError::Path(format!("path `{raw}` leaves the workspace")));
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

fn check_snapshot(snapshot: &FileSnapshot) -> Result<(), CaptureError> {
    if snapshot.size != snapshot.bytes.len() as u64 {
        return Err(CaptureError::Snapshot("size does not match bytes".into()));
    }
    if snapshot.hash64 != xxh3_64(&snapshot.bytes) {
        return Err(CaptureError::Snapshot("hash64 does not match bytes".into()));
    }
    Ok(())
}

fn optional_path(path: Option<String>) -> Result<Option<String>, CaptureError> {
    path.map(|path| workspace_relative(&path)).transpose()
}

/// Validates the undo contract and attaches a bounded unified diff.
pub fn capture(request: CaptureRequest) -> Result<UncommittedChange, CaptureError> {
    if request.call_id.is_empty() {
        return Err(CaptureError::EmptyCallId);
    }
    if request.tool.is_empty() {
        return Err(CaptureError::EmptyTool);
    }
    let old_path = optional_path(request.old_path)?;
    let new_path = optional_path(request.new_path)?;
    if let Some(snapshot) = &request.before {
        check_snapshot(snapshot)?;
    }
    if let Some(snapshot) = &request.after {
        check_snapshot(snapshot)?;
    }
    match request.kind {
        ChangeKind::Added => {
            require(
                old_path.is_none() && new_path.is_some(),
                "added files have only a new path",
            )?;
            require(
                request.before.is_none() && request.after.is_some(),
                "added files have only an after snapshot",
            )?;
        }
        ChangeKind::Deleted => {
            require(
                old_path.is_some() && new_path.is_none(),
                "deleted files have only an old path",
            )?;
            require(
                request.before.is_some() && request.after.is_none(),
                "deleted files have only a before snapshot",
            )?;
        }
        ChangeKind::Modified => {
            require(
                old_path.is_some() && old_path == new_path,
                "edits keep the same relative path",
            )?;
            require(
                request.before.is_some() && request.after.is_some(),
                "edits have before and after snapshots",
            )?;
        }
        ChangeKind::Renamed => {
            require(
                old_path
                    .as_ref()
                    .zip(new_path.as_ref())
                    .is_some_and(|(old, new)| old != new),
                "renames have two different relative paths",
            )?;
            require(
                request.before.is_some() && request.after.is_some(),
                "renames have before and after snapshots",
            )?;
        }
    }
    let patch = project_patch(
        old_path.as_deref(),
        new_path.as_deref(),
        request.before.as_ref().map(|snapshot| snapshot.bytes.as_slice()),
        request.after.as_ref().map(|snapshot| snapshot.bytes.as_slice()),
        &request.limits,
    );
    Ok(UncommittedChange {
        call_id: request.call_id,
        tool: request.tool,
        kind: request.kind,
        old_path,
        new_path,
        before: request.before,
        after: request.after,
        patch: patch.text,
        patch_bytes: patch.bytes,
        patch_lines: patch.lines,
        added_lines: patch.added_lines,
        removed_lines: patch.removed_lines,
        truncated: patch.truncated,
        truncation_reason: patch.truncation_reason,
    })
}

fn require(ok: bool, message: &str) -> Result<(), CaptureError> {
    if ok {
        Ok(())
    } else {
        Err(CaptureError::Shape(message.to_owned()))
    }
}

/// In-memory projection of successful edit and write effects, in apply order.
#[derive(Clone, Debug, Default)]
pub struct ChangeLog {
    changes: Vec<UncommittedChange>,
}

impl ChangeLog {
    pub fn new() -> Self {
        Self { changes: Vec::new() }
    }

    pub fn record(&mut self, change: UncommittedChange) {
        self.changes.push(change);
    }

    /// A copy of the live projection. Order is the order calls were recorded.
    pub fn project(&self) -> Vec<UncommittedChange> {
        self.changes.clone()
    }

    /// Drops every change from `call_id` and returns those records in apply order.
    /// Workspace files are left untouched.
    pub fn rollback_call(&mut self, call_id: &str) -> Vec<UncommittedChange> {
        let mut kept = Vec::new();
        let mut removed = Vec::new();
        for change in self.changes.drain(..) {
            if change.call_id == call_id {
                removed.push(change);
            } else {
                kept.push(change);
            }
        }
        self.changes = kept;
        removed
    }

    /// Drops the change from `call_id` whose old or new path is `relative_path`.
    /// Workspace files are left untouched.
    pub fn rollback_path(&mut self, call_id: &str, relative_path: &str) -> Option<UncommittedChange> {
        let Ok(relative_path) = workspace_relative(relative_path) else {
            return None;
        };
        let position = self.changes.iter().position(|change| {
            change.call_id == call_id
                && (change.old_path.as_deref() == Some(relative_path.as_str())
                    || change.new_path.as_deref() == Some(relative_path.as_str()))
        })?;
        Some(self.changes.remove(position))
    }
}
