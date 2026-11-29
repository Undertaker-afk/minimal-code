//! Typed conflict, validation, compensation, and I/O errors for workspace undo.

use std::fmt;

use thiserror::Error;

/// Why an undo preflight check detected a conflict on a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictReason {
    /// On-disk bytes differ from the recorded post-edit snapshot.
    ModifiedExternally {
        expected_size: u64,
        expected_hash64: u64,
        actual_size: u64,
        actual_hash64: u64,
    },
    /// Expected the post-edit file to exist on disk, but it is missing.
    MissingOnDisk,
    /// Expected the restoration target path to be absent, but a file already exists there.
    AlreadyExists,
    /// Path on disk is a directory, symlink, or other non-regular file.
    NotRegularFile,
}

impl fmt::Display for ConflictReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModifiedExternally {
                expected_size,
                expected_hash64,
                actual_size,
                actual_hash64,
            } => write!(
                f,
                "modified externally (expected {expected_size} bytes #{expected_hash64:016x}, found {actual_size} bytes #{actual_hash64:016x})"
            ),
            Self::MissingOnDisk => f.write_str("file is missing on disk"),
            Self::AlreadyExists => f.write_str("a file already exists at the restoration path"),
            Self::NotRegularFile => f.write_str("target on disk is a symlink, directory, or non-regular file"),
        }
    }
}

/// One conflict discovered during preflight before any file on disk is mutated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoConflict {
    pub call_id: String,
    pub path: String,
    pub reason: ConflictReason,
}

impl fmt::Display for UndoConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (call {}): {}", self.path, self.call_id, self.reason)
    }
}

/// Why an [`crate::UndoChange`] failed structural or workspace-boundary validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidChangeReason {
    /// Path escapes the workspace root (or traverses through a symlink/junction outside it).
    PathEscape { path: String, detail: String },
    /// Path targets a protected area (for example `.git/` or `.mc/`).
    Protected { path: String, reason: String },
    /// Path is empty, contains NUL, ends with a separator, or resolves to the workspace root.
    InvalidPath { path: String, detail: String },
    /// Change fields (`kind`, `old_path`, `new_path`, `before`, `after`) are inconsistent.
    MalformedChange { detail: String },
    /// Snapshot `size` or `hash64` does not match its `bytes`.
    SnapshotIntegrity {
        role: &'static str,
        expected_size: u64,
        expected_hash64: u64,
        actual_size: u64,
        actual_hash64: u64,
    },
}

impl fmt::Display for InvalidChangeReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PathEscape { path, detail } => write!(f, "path `{path}` escapes workspace: {detail}"),
            Self::Protected { path, reason } => write!(f, "protected path `{path}`: {reason}"),
            Self::InvalidPath { path, detail } => write!(f, "invalid path `{path}`: {detail}"),
            Self::MalformedChange { detail } => write!(f, "malformed undo change: {detail}"),
            Self::SnapshotIntegrity {
                role,
                expected_size,
                expected_hash64,
                actual_size,
                actual_hash64,
            } => write!(
                f,
                "{role} snapshot integrity mismatch (declared {expected_size} bytes #{expected_hash64:016x}, actual {actual_size} bytes #{actual_hash64:016x})"
            ),
        }
    }
}

/// Validation failure for one [`crate::UndoChange`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidChangeError {
    pub call_id: String,
    pub path: Option<String>,
    pub reason: InvalidChangeReason,
}

impl fmt::Display for InvalidChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.path {
            Some(path) => write!(f, "{path} (call {}): {}", self.call_id, self.reason),
            None => write!(f, "call {}: {}", self.call_id, self.reason),
        }
    }
}

/// An error encountered while compensating an already-applied mutation after a mid-undo failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompensationFailure {
    pub path: String,
    pub message: String,
}

impl fmt::Display for CompensationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// Errors returned by preflight or undo execution.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum UndoError {
    #[error("invalid undo changes:\n{}", format_list(.0))]
    InvalidChanges(Vec<InvalidChangeError>),

    #[error("undo conflicts detected (no files were modified):\n{}", format_list(.0))]
    Conflicts(Vec<UndoConflict>),

    #[error("undo failed on `{path}` (call {call_id}): {message}")]
    ApplyFailed {
        call_id: String,
        path: String,
        message: String,
        /// `true` when every previously mutated path was restored to its pre-undo state.
        compensated: bool,
        compensation_errors: Vec<CompensationFailure>,
    },

    #[error("i/o error while inspecting `{path}`: {message}")]
    Io { path: String, message: String },
}

fn format_list<T: fmt::Display>(items: &[T]) -> String {
    items.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
}
