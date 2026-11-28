//! Typed refusals. Variants stay specific so a caller can show the next action
//! without parsing text.

use std::fmt;

use crate::record::Phase;

/// Failure of an append or a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// An identifier failed validation. The string is the identifier kind (`session`, `task`,
    /// `attempt`, `event key`).
    InvalidId(&'static str),
    /// A payload field has the wrong shape. `field` is the `history_records` column name.
    InvalidField { field: &'static str, reason: &'static str },
    /// `limit` is outside `1..=100`.
    PageLimit { max: u32, got: u32 },
    /// The session already holds the configured number of records.
    Capacity { max: usize },
    /// `event_key` was reused for a different payload. Nothing was written.
    IdempotencyConflict,
    /// The first record of a task must be a `transition` into `queued`.
    OpeningRequired,
    /// A `transition` stayed on the same phase. Use `usage` or `annotation`.
    NotATransition,
    /// This phase cannot follow the task's current phase on the same attempt.
    InvalidTransition { from: Phase, to: Phase },
    /// A new attempt was appended while the previous attempt is still open.
    AttemptStillOpen { phase: Phase },
    /// The attempt is already terminal. A retry needs a new `attempt_id` and phase `queued`.
    AttemptClosed { phase: Phase },
    /// `usage` or `annotation` tried to change a field that only a `transition` may change.
    Frozen { field: &'static str },
    /// Underlying persistence backend failure (e.g. SQLite I/O or lock error).
    Storage(String),
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidId(what) => write!(f, "invalid {what} id"),
            Error::InvalidField { field, reason } => write!(f, "invalid {field}: {reason}"),
            Error::PageLimit { max, got } => write!(f, "page limit {got} is outside 1..={max}"),
            Error::Capacity { max } => write!(f, "session history is full ({max} records)"),
            Error::IdempotencyConflict => f.write_str("event key was reused for a different payload"),
            Error::OpeningRequired => f.write_str("a task opens with a transition to queued"),
            Error::NotATransition => f.write_str("a transition must change phase or attempt"),
            Error::InvalidTransition { from, to } => write!(f, "cannot move from {from} to {to}"),
            Error::AttemptStillOpen { phase } => write!(f, "attempt is still {phase}"),
            Error::AttemptClosed { phase } => write!(f, "attempt is {phase}; retry with a new attempt id"),
            Error::Frozen { field } => write!(f, "{field} is frozen on this record kind"),
            Error::Storage(detail) => write!(f, "storage error: {detail}"),
        }
    }
}

impl std::error::Error for Error {}
