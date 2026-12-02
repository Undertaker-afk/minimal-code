//! Failures from inspection, candidate preparation, and promotion.

use std::path::PathBuf;

use crate::types::{InterruptAt, OperationId};

/// Errors from the local Git integration service.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid git repository at `{}`: {reason}", path.display())]
    InvalidRepo { path: PathBuf, reason: String },

    #[error("invalid {kind} `{value}`")]
    InvalidId { kind: &'static str, value: String },

    #[error("invalid reference `{reference}`: {reason}")]
    InvalidRef { reference: String, reason: String },

    #[error("invalid integration request: {0}")]
    InvalidRequest(String),

    #[error("commit `{commit}` is not in the completed task range")]
    NotInRange { commit: String },

    #[error("commit `{commit}` is a merge; cherry-pick a linear commit")]
    MergeCommit { commit: String },

    #[error("commit `{commit}` is listed more than once")]
    DuplicateCommit { commit: String },

    #[error("task head moved from `{expected}` to `{actual}`")]
    SourceMoved { expected: String, actual: String },

    #[error("target moved from `{expected}` to `{actual}`")]
    TargetMoved { expected: String, actual: String },

    #[error("checkout `{}` is dirty ({})", checkout.display(), paths.join(", "))]
    DirtyCheckout { checkout: PathBuf, paths: Vec<String> },

    #[error("candidate `{candidate}` is not a fast-forward of `{target}`")]
    NotFastForward { target: String, candidate: String },

    #[error("approval does not match the prepared candidate: {0}")]
    ApprovalMismatch(String),

    #[error("checks failed for `{operation}`; the candidate was kept")]
    ChecksFailed { operation: OperationId },

    #[error("check rejected: {reason}")]
    CheckRejected { reason: String },

    #[error("operation `{operation}` already promoted the target; abort will not move it")]
    AlreadyPromoted { operation: OperationId },

    #[error("operation `{operation}` still has an unresolved worktree ({})", paths.join(", "))]
    UnresolvedWorktree { operation: OperationId, paths: Vec<String> },

    #[error("operation `{operation}` is in the middle of promotion")]
    Busy { operation: OperationId },

    #[error("unknown git operation `{0}`")]
    UnknownOperation(String),

    #[error("request `{request_id}` is already reserved: {reason}")]
    DuplicateRequest { request_id: String, reason: String },

    #[error("worktree path `{}` is already occupied", path.display())]
    OccupiedPath { path: PathBuf },

    #[error("ref `{reference}` is already reserved")]
    OccupiedRef { reference: String },

    #[error("git operation `{operation}` interrupted at {at:?}")]
    Interrupted { operation: OperationId, at: InterruptAt },

    #[error("operation `{operation}` does not match the repository: {detail}")]
    Inconsistent { operation: OperationId, detail: String },

    #[error("could not lock `{}`", path.display())]
    LockBusy { path: PathBuf },

    #[error(transparent)]
    Review(#[from] mc_review::ReviewError),

    #[error("git command failed ({args}): {message}")]
    Git { args: String, message: String },

    #[error("failed to parse git output ({context}): {message}")]
    Parse { context: String, message: String },

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("journal error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Crate result alias.
pub type Result<T> = std::result::Result<T, Error>;
