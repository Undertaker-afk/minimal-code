//! Typed revision metadata, bounded diff entries, and review configuration.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Validated canonical Git commit object ID (40-hex SHA-1 or 64-hex SHA-256).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommitOid(String);

impl CommitOid {
    /// Parses a full lowercase hex commit object ID (40 or 64 hex chars).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if (trimmed.len() == 40 || trimmed.len() == 64)
            && trimmed.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            Some(Self(trimmed.to_owned()))
        } else {
            None
        }
    }

    /// Full canonical commit SHA string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Seven-character abbreviated prefix of the commit SHA.
    pub fn short(&self) -> &str {
        &self.0[..self.0.len().min(7)]
    }
}

impl fmt::Display for CommitOid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Typed metadata for one immutable Git commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionMetadata {
    /// Resolved immutable commit object ID.
    pub oid: CommitOid,
    /// Abbreviated commit object ID reported by Git.
    pub short_oid: String,
    /// Caller-supplied revision expression that resolved to `oid`.
    pub requested_ref: String,
    /// Canonical tree object ID for this commit.
    pub tree_oid: String,
    /// Direct parent commit OIDs in Git parent order.
    pub parent_oids: Vec<CommitOid>,
    /// Single-line commit subject.
    pub summary: String,
    pub author_name: String,
    pub author_email: String,
    /// Strict ISO-8601 author timestamp (`%aI`).
    pub authored_at: String,
    pub committer_name: String,
    pub committer_email: String,
    /// Strict ISO-8601 committer timestamp (`%cI`).
    pub committed_at: String,
}

/// Pair of resolved immutable commits being reviewed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionPair {
    pub base: RevisionMetadata,
    pub head: RevisionMetadata,
    /// Merge base between `base` and `head`, or `None` for unrelated histories.
    pub merge_base: Option<CommitOid>,
    pub same_commit: bool,
    pub same_tree: bool,
}

/// Per-file change classification from Git tree diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

/// Why a file's unified diff payload was bounded or omitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchTruncationReason {
    MaxLinesPerFile,
    MaxBytesPerFile,
    MaxTotalPatchBytes,
}

/// Bounded per-file unified diff and full change statistics for frontend rendering.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedFile {
    /// Repository-relative display path (`/` separated): `new_path` when present, else `old_path`.
    pub path: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub kind: FileChangeKind,
    /// Rename/copy similarity percentage (`0..=100`) when reported by Git.
    pub similarity: Option<u8>,
    pub is_binary: bool,
    /// Full file line additions across the entire diff (0 for binary).
    pub added_lines: usize,
    /// Full file line deletions across the entire diff (0 for binary).
    pub removed_lines: usize,
    /// Bounded per-file unified diff text (`git diff` format).
    pub patch: String,
    /// UTF-8 byte length of `patch`.
    pub patch_bytes: usize,
    /// Number of lines in `patch`.
    pub patch_lines: usize,
    /// True if `patch` was shortened or omitted due to [`ReviewLimits`].
    pub truncated: bool,
    pub truncation_reason: Option<PatchTruncationReason>,
}

/// Aggregate review statistics across the entire `base..head` diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewSummary {
    /// Total changed files between `base` and `head` before `max_files` truncation.
    pub total_files: usize,
    /// Number of files included in [`DiffReview::files`].
    pub returned_files: usize,
    /// True when `total_files > returned_files`.
    pub files_truncated: bool,
    /// True when `files_truncated` is true or any returned file has `truncated == true`.
    pub any_truncated: bool,
    /// Total added lines across all changed files.
    pub total_added_lines: usize,
    /// Total removed lines across all changed files.
    pub total_removed_lines: usize,
    /// Sum of `patch_bytes` across all returned files.
    pub total_patch_bytes: usize,
    /// Count of binary changed files across all changed files.
    pub binary_files: usize,
}

/// Configurable bounds for diff review extraction.
///
/// Defaults align with `mc-frontend` (`400` lines / `48_000` bytes per file).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewLimits {
    /// Maximum number of changed files included in [`DiffReview::files`].
    pub max_files: usize,
    /// Maximum lines retained in each file's `patch`.
    pub max_patch_lines_per_file: usize,
    /// Maximum UTF-8 bytes retained in each file's `patch`.
    pub max_patch_bytes_per_file: usize,
    /// Maximum total bytes across all `patch` payloads in one review.
    pub max_total_patch_bytes: usize,
    /// Unified diff context lines (`-U<n>`).
    pub context_lines: u32,
    /// Enable rename detection (`-M`).
    pub detect_renames: bool,
    /// Optional rename similarity threshold percentage (`0..=100`).
    pub rename_threshold: Option<u8>,
}

impl Default for ReviewLimits {
    fn default() -> Self {
        Self {
            max_files: 256,
            max_patch_lines_per_file: 400,
            max_patch_bytes_per_file: 48_000,
            max_total_patch_bytes: 1_048_576,
            context_lines: 3,
            detect_renames: true,
            rename_threshold: None,
        }
    }
}

/// Complete read-only diff review output for frontend consumption.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffReview {
    /// Canonical repository root (top-level working tree or bare git dir).
    pub repo_root: PathBuf,
    pub revisions: RevisionPair,
    pub limits: ReviewLimits,
    pub summary: ReviewSummary,
    pub files: Vec<ReviewedFile>,
}

/// Input parameters for [`crate::review_commits`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRequest {
    pub repo_path: PathBuf,
    pub base: String,
    pub head: String,
    pub limits: ReviewLimits,
}

impl ReviewRequest {
    pub fn new(repo_path: impl Into<PathBuf>, base: impl Into<String>, head: impl Into<String>) -> Self {
        Self {
            repo_path: repo_path.into(),
            base: base.into(),
            head: head.into(),
            limits: ReviewLimits::default(),
        }
    }

    pub fn with_limits(mut self, limits: ReviewLimits) -> Self {
        self.limits = limits;
        self
    }
}
