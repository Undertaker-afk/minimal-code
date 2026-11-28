//! Process runner: exec sessions, background jobs, environment hygiene.
//!
//! One fresh process per command, with an explicit working directory and a
//! scrubbed environment. Output is raw stdout/stderr bytes split into lines
//! with timestamps. Shaping (ANSI strip, compressors, `out://`) belongs to
//! `mc-shape`.

mod env;
mod error;
mod output;
mod proc;
mod session;
mod shell;

pub use error::Error;
pub use output::{Output, OutputLine, Stream};
pub use session::{Config, Event, Outcome, Session};
pub use shell::{ShellInfo, ShellKind};

use std::fmt;
use std::time::Duration;

/// Yield window when the caller does not pass one.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(15);

/// Hard cap on a single `start` / `continue` / `kill` wait.
pub const MAX_WAIT: Duration = Duration::from_secs(240);

/// Live background jobs one [`Session`] will keep.
pub const MAX_LIVE_JOBS: usize = 16;

/// Id of a job returned as [`Outcome::Running`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JobId(pub u64);

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
