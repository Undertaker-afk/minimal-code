//! Typed error definitions for read-only diff review.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Which side of a commit comparison failed reference resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefRole {
    Base,
    Head,
}

impl fmt::Display for RefRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefRole::Base => f.write_str("base"),
            RefRole::Head => f.write_str("head"),
        }
    }
}

/// Errors returned by [`crate::review_commits`] and [`crate::inspect_diff`].
#[derive(Debug, thiserror::Error)]
pub enum ReviewError {
    #[error("invalid git repository at `{}`: {reason}", path.display())]
    InvalidRepo { path: PathBuf, reason: String },

    #[error("invalid {role} reference `{reference}`: {reason}")]
    InvalidRef {
        role: RefRole,
        reference: String,
        reason: String,
    },

    #[error("invalid review limits: {0}")]
    InvalidLimits(String),

    #[error("git command failed ({args}): {message}")]
    GitCommand { args: String, message: String },

    #[error("failed to parse git output ({context}): {message}")]
    Parse { context: String, message: String },

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

/// Crate result alias.
pub type Result<T> = std::result::Result<T, ReviewError>;
