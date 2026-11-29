//! Before/after snapshot contract supplied by live diff capture for workspace edit/write calls.
//!
//! Shell (`run`) side effects are explicitly excluded from this contract.

use mc_core::{Tag, VersionId};
use xxhash_rust::xxh3::xxh3_64;

/// Exact raw file state captured before or after a workspace `edit` or `write` tool call.
///
/// Raw bytes are preserved verbatim (including BOM, CRLF/LF/mixed line endings, and final newline).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSnapshot {
    pub bytes: Vec<u8>,
    pub size: u64,
    pub hash64: u64,
    pub tag: Option<Tag>,
    pub version: Option<VersionId>,
}

impl FileSnapshot {
    /// Builds a snapshot from raw on-disk bytes, computing `size` and `hash64` (`xxh3_64`).
    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        let bytes = bytes.into();
        let size = bytes.len() as u64;
        let hash64 = xxh3_64(&bytes);
        Self {
            bytes,
            size,
            hash64,
            tag: None,
            version: None,
        }
    }

    /// Attaches optional snapshot-store metadata for diagnostics.
    pub fn with_store_ids(mut self, tag: Option<Tag>, version: Option<VersionId>) -> Self {
        self.tag = tag;
        self.version = version;
        self
    }

    /// Returns `true` when `size` and `hash64` match `bytes`.
    pub fn verify_integrity(&self) -> bool {
        self.size == self.bytes.len() as u64 && self.hash64 == xxh3_64(&self.bytes)
    }

    /// Returns `true` when `actual` matches this snapshot byte-for-byte.
    pub fn matches_bytes(&self, actual: &[u8]) -> bool {
        self.size == actual.len() as u64 && self.hash64 == xxh3_64(actual) && self.bytes.as_slice() == actual
    }
}

/// Kind of file mutation produced by an `edit` or `write` tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One undoable file change recorded by live edit/write capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoChange {
    pub call_id: String,
    pub kind: ChangeKind,
    /// Workspace-relative `/`-separated source path (`None` for [`ChangeKind::Added`]).
    pub old_path: Option<String>,
    /// Workspace-relative `/`-separated target path (`None` for [`ChangeKind::Deleted`]).
    pub new_path: Option<String>,
    /// Exact bytes before the tool call (`None` for [`ChangeKind::Added`]).
    pub before: Option<FileSnapshot>,
    /// Exact bytes after the tool call (`None` for [`ChangeKind::Deleted`]).
    pub after: Option<FileSnapshot>,
}

impl UndoChange {
    /// Convenience constructor for a newly created file.
    pub fn added(call_id: impl Into<String>, path: impl Into<String>, after: FileSnapshot) -> Self {
        Self {
            call_id: call_id.into(),
            kind: ChangeKind::Added,
            old_path: None,
            new_path: Some(path.into()),
            before: None,
            after: Some(after),
        }
    }

    /// Convenience constructor for a modified file.
    pub fn modified(
        call_id: impl Into<String>,
        path: impl Into<String>,
        before: FileSnapshot,
        after: FileSnapshot,
    ) -> Self {
        let path = path.into();
        Self {
            call_id: call_id.into(),
            kind: ChangeKind::Modified,
            old_path: Some(path.clone()),
            new_path: Some(path),
            before: Some(before),
            after: Some(after),
        }
    }

    /// Convenience constructor for a deleted file.
    pub fn deleted(call_id: impl Into<String>, path: impl Into<String>, before: FileSnapshot) -> Self {
        Self {
            call_id: call_id.into(),
            kind: ChangeKind::Deleted,
            old_path: Some(path.into()),
            new_path: None,
            before: Some(before),
            after: None,
        }
    }

    /// Convenience constructor for a renamed (and optionally edited) file.
    pub fn renamed(
        call_id: impl Into<String>,
        old_path: impl Into<String>,
        new_path: impl Into<String>,
        before: FileSnapshot,
        after: FileSnapshot,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            kind: ChangeKind::Renamed,
            old_path: Some(old_path.into()),
            new_path: Some(new_path.into()),
            before: Some(before),
            after: Some(after),
        }
    }

    /// Primary display path (`new_path` when present, else `old_path`).
    pub fn display_path(&self) -> Option<&str> {
        self.new_path.as_deref().or(self.old_path.as_deref())
    }
}
