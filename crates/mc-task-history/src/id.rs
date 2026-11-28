//! Opaque text identifiers. The alphabet matches the task mailbox so the same
//! session and task strings can be stored in `history_records` without a second encoding.
//! `attempt_id` is text, not an integer.

use std::fmt;

use crate::error::{Error, Result};

fn valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

macro_rules! ident {
    ($(#[$doc:meta])* $name:ident, $what:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Accepts 1..=64 ASCII alphanumerics and `. _ - :`.
            pub fn new(s: impl Into<String>) -> Result<Self> {
                let s = s.into();
                if valid_ident(&s) {
                    Ok(Self(s))
                } else {
                    Err(Error::InvalidId($what))
                }
            }

            /// The validated text stored in SQLite.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

ident!(
    /// Session that owns the row. Queries never cross this boundary.
    SessionId,
    "session"
);
ident!(
    /// Stable task id. A retry keeps this id and changes [`AttemptId`](crate::AttemptId).
    TaskId,
    "task"
);
ident!(
    /// One attempt of a task. Text, matching `history_records.attempt_id`.
    AttemptId,
    "attempt"
);
ident!(
    /// Caller idempotency key, unique per session. A replay of the same payload returns the
    /// original row and must not allocate a new `seq`.
    EventKey,
    "event key"
);

/// Monotonic per-session position. Matches `history_records.seq`: positive, fits in `i64`,
/// never reused. Keyset cursors are this value, exclusive.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Seq(u64);

impl Seq {
    /// Rebuild a cursor or a stored `seq`. `0` and values above `i64::MAX` are refused.
    pub fn from_raw(n: u64) -> Option<Self> {
        if n == 0 || n > i64::MAX as u64 {
            None
        } else {
            Some(Self(n))
        }
    }

    /// Numeric value stored in `history_records.seq` and returned by `mc_db::history::next_seq`.
    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Seq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
