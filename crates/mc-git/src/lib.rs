//! # mc-git
//!
//! Trusted local Git integration: inspect a completed task, prepare a candidate,
//! and promote only with an approval bound to that candidate and the expected target.
//!
//! ## Safety Guarantees
//!
//! - No push operations are performed
//! - Target refs are never reset or cleaned arbitrarily
//! - Promotion is always approval-bound and idempotent
//! - Conflict resolution preserves in-progress work in the worktree
//! - Journal recovery never cherry-picks; it only ever validates or reports state
//! - All Git invocations are read-only except for approved promotion operations
//! - GIT_OPTIONAL_LOCKS=0, --no-ext-diff, --no-textconv, --no-pager are used
//! - Worktrees share one journal under the Git common directory

pub mod error;
mod git;
mod journal;
pub mod service;
pub mod types;

pub use error::{Error, Result};
pub use service::GitService;
pub use types::{
    AbortReport, Approval, Candidate, CheckResult, CompletedTask, GitCheck, InterruptAt, OperationId, Phase,
    PrepareRequest, PromoteMethod, Promotion, Recovery, SourceCommit, TaskInspection,
};
