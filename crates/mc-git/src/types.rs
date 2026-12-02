//! Typed inputs and outputs for local task integration.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use mc_review::{CommitOid, DiffReview, ReviewLimits, RevisionMetadata};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Stable id for one integration attempt.
///
/// The id is also the suffix of `refs/heads/mc/integrate/<id>`. A repeated
/// `request_id` resolves back to the original operation instead of reserving
/// another branch.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OperationId(String);

impl OperationId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn generate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self(format!("op{nanos:x}{n:x}"))
    }

    pub(crate) fn from_stored(raw: &str) -> Result<Self> {
        if valid_token(raw) {
            Ok(Self(raw.to_owned()))
        } else {
            Err(Error::InvalidId {
                kind: "operation id",
                value: raw.to_owned(),
            })
        }
    }
}

impl fmt::Display for OperationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a test or a crash drill stops the state machine.
///
/// The journal is durable before the stop, so [`crate::GitService::recover`]
/// can tell a finished ref update from one that never started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterruptAt {
    /// Intent is journaled. The worktree does not exist yet.
    BeforeWorktree,
    /// The detached worktree exists at the target tip. No commit has been applied.
    AfterWorktree,
    /// Promotion intent is journaled. The target ref has not moved.
    BeforePromote,
    /// The target ref already names the candidate. The journal is not marked promoted yet.
    AfterPromote,
}

/// Journal phase for one operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Reserved,
    WorktreeReady,
    Prepared,
    Conflict,
    Approved,
    Promoting,
    Promoted,
    Abandoned,
}

/// How a promotion updated the target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromoteMethod {
    /// The branch was checked out. The host fast-forwarded that checkout.
    FastForward { checkout: PathBuf },
    /// The branch was not checked out. The host compare-and-swapped the ref.
    CompareAndSwap,
}

/// A completed task whose Git inputs are pinned by the caller.
///
/// `base` and `head` are resolved to commits before any candidate work.
/// When `refs/heads/mc/task/<task_id>` exists it must name `head` at prepare,
/// approve, and promote time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletedTask {
    pub task_id: String,
    pub base: String,
    pub head: String,
}

/// One commit reachable from the task head and not from the task base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCommit {
    pub oid: CommitOid,
    pub summary: String,
    pub parents: Vec<CommitOid>,
}

/// Immutable inspection of a completed task. The diff is between commits, so a
/// dirty parent checkout does not appear in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskInspection {
    pub task_id: String,
    pub base: RevisionMetadata,
    pub head: RevisionMetadata,
    pub merge_base: Option<CommitOid>,
    /// Oldest first. Does not include `base`.
    pub commits: Vec<SourceCommit>,
    /// `refs/heads/mc/task/<task_id>` when that ref exists.
    pub task_branch: Option<String>,
    pub task_branch_oid: Option<CommitOid>,
    pub task_branch_matches_head: bool,
    pub diff: DiffReview,
}

/// Read-only `git` argv run in the integration worktree after a clean cherry-pick.
///
/// Arbitrary programs are rejected. Shell access waits for the sandbox in
/// PLAN.md §21.3.3. A non-zero exit leaves the candidate in place and blocks approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCheck {
    pub args: Vec<String>,
}

/// Captured result of one [`GitCheck`]. Excerpts are capped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub args: Vec<String>,
    pub exit_code: Option<i32>,
    pub passed: bool,
    pub stdout_excerpt: String,
    pub stderr_excerpt: String,
}

/// Request to build an integration candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrepareRequest {
    pub task: CompletedTask,
    /// Local branch (`main` or `refs/heads/main`). Remote-tracking refs are rejected.
    pub target_ref: String,
    /// Commits to cherry-pick, in order. Each must be in the inspected task range.
    pub source_commits: Vec<String>,
    /// Absolute path for the integration worktree. The directory must not exist.
    /// Paths may contain spaces. When omitted, a directory under the system temp dir is used.
    pub worktree_path: Option<PathBuf>,
    pub checks: Vec<GitCheck>,
    /// When set, a second prepare with the same id returns the original operation.
    pub request_id: Option<String>,
    pub limits: ReviewLimits,
}

impl PrepareRequest {
    pub fn new(
        task: CompletedTask,
        target_ref: impl Into<String>,
        source_commits: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            task,
            target_ref: target_ref.into(),
            source_commits: source_commits.into_iter().map(Into::into).collect(),
            worktree_path: None,
            checks: Vec::new(),
            request_id: None,
            limits: ReviewLimits::default(),
        }
    }

    pub fn worktree_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.worktree_path = Some(path.into());
        self
    }

    pub fn request_id(mut self, id: impl Into<String>) -> Self {
        self.request_id = Some(id.into());
        self
    }

    pub fn check(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.checks.push(GitCheck {
            args: args.into_iter().map(Into::into).collect(),
        });
        self
    }

    pub fn limits(mut self, limits: ReviewLimits) -> Self {
        self.limits = limits;
        self
    }
}

/// Explicit approval. Every field has to match the prepared candidate and the
/// target tip that was current when the caller decided.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub operation_id: OperationId,
    pub candidate: CommitOid,
    pub target_ref: String,
    pub expected_target: CommitOid,
    pub source_commits: Vec<CommitOid>,
    pub task_base: CommitOid,
    pub task_head: CommitOid,
}

/// A candidate worktree and, once cherry-pick succeeds, the commit the target would become.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub operation_id: OperationId,
    pub task_id: String,
    pub phase: Phase,
    pub target_ref: String,
    pub expected_target: CommitOid,
    pub task_base: CommitOid,
    pub task_head: CommitOid,
    pub source_commits: Vec<CommitOid>,
    /// Set once every selected commit applied cleanly.
    pub candidate: Option<CommitOid>,
    pub worktree: PathBuf,
    pub integrate_ref: String,
    pub conflicted_paths: Vec<String>,
    pub checks: Vec<CheckResult>,
    pub checks_passed: bool,
    /// Diff from the expected target to the candidate. Absent on conflict or before the candidate exists.
    pub diff: Option<DiffReview>,
    pub approval: Option<Approval>,
}

impl Candidate {
    /// Builds an explicit [`Approval`] bound to this candidate and its inputs.
    ///
    /// Returns `None` when the candidate commit is not ready, checks failed, or
    /// the operation is in a conflict/abandoned state.
    pub fn to_approval(&self) -> Option<Approval> {
        let candidate = self.candidate.clone()?;
        if !self.checks_passed || !matches!(self.phase, Phase::Prepared | Phase::Approved) {
            return None;
        }
        Some(Approval {
            operation_id: self.operation_id.clone(),
            candidate,
            target_ref: self.target_ref.clone(),
            expected_target: self.expected_target.clone(),
            source_commits: self.source_commits.clone(),
            task_base: self.task_base.clone(),
            task_head: self.task_head.clone(),
        })
    }
}

/// Result of moving the target to the approved candidate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Promotion {
    pub operation_id: OperationId,
    pub target_ref: String,
    pub previous: CommitOid,
    pub promoted: CommitOid,
    pub method: PromoteMethod,
}

/// What recovery found without applying commits again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    /// The target is still the expected tip. Promotion has not happened.
    Pending(Candidate),
    /// The target already names the approved candidate.
    ///
    /// `checkout_clean` is `None` when the branch is not checked out. `Some(false)`
    /// means the ref matches but the checkout was dirty or its `HEAD` differed.
    /// Recovery does not clean or reset that checkout.
    Promoted {
        promotion: Promotion,
        checkout_clean: Option<bool>,
    },
    /// The target is neither the expected tip nor the approved candidate.
    TargetMoved {
        expected: CommitOid,
        actual: CommitOid,
        candidate: Option<CommitOid>,
    },
    /// Cherry-pick stopped. The integration worktree is still on disk.
    Conflict(Candidate),
    /// No promotion is in flight.
    Idle(Candidate),
}

/// What [`crate::GitService::abort`] removed. The target ref and the task branch are never moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbortReport {
    pub operation_id: OperationId,
    pub removed_worktree: bool,
    pub removed_integrate_ref: bool,
}

pub(crate) fn valid_token(raw: &str) -> bool {
    (1..=80).contains(&raw.len())
        && !raw.contains("..")
        && !raw.starts_with('.')
        && !raw.ends_with(".lock")
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(crate) fn require_token(kind: &'static str, raw: &str) -> Result<()> {
    if valid_token(raw) {
        Ok(())
    } else {
        Err(Error::InvalidId {
            kind,
            value: raw.to_owned(),
        })
    }
}

pub(crate) fn parse_oid(raw: &str) -> Result<CommitOid> {
    CommitOid::parse(raw.trim()).ok_or_else(|| Error::Parse {
        context: "commit oid".to_owned(),
        message: format!("unexpected commit oid `{raw}`"),
    })
}
