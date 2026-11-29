//! Read-only Git diff review for `minimal code`.
//!
//! Inspects two immutable commits (`base` and `head`) in a local Git
//! repository using controlled read-only Git invocations (`GIT_OPTIONAL_LOCKS=0`,
//! `--no-ext-diff`, `--no-textconv`, `--no-pager`), without mutating refs,
//! index, or working tree checkout. Produces typed commit metadata and
//! bounded per-file unified diffs ready for frontend rendering.

mod error;
mod git;
mod types;

use std::path::Path;

pub use error::{RefRole, Result, ReviewError};
pub use types::{
    CommitOid, DiffReview, FileChangeKind, PatchTruncationReason, ReviewLimits, ReviewRequest, ReviewSummary,
    ReviewedFile, RevisionMetadata, RevisionPair,
};

/// Inspects immutable `base` and `head` commits in a local repository.
pub fn review_commits(request: &ReviewRequest) -> Result<DiffReview> {
    git::inspect(request)
}

/// Convenience wrapper for [`review_commits`].
pub fn inspect_diff(repo_path: impl AsRef<Path>, base: &str, head: &str, limits: ReviewLimits) -> Result<DiffReview> {
    let request = ReviewRequest::new(repo_path.as_ref(), base, head).with_limits(limits);
    review_commits(&request)
}
