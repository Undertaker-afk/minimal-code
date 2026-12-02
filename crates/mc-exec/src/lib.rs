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
pub use session::{Config, Event, Outcome, SandboxLaunch, Session};
pub use shell::{ShellInfo, ShellKind};

use std::fmt;
use std::time::Duration;

/// Yield window when the caller does not pass one.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(15);

/// Hard cap on a single `start` / `continue` / `kill` wait.
pub const MAX_WAIT: Duration = Duration::from_secs(240);

/// Live background jobs one [`Session`] will keep.
pub const MAX_LIVE_JOBS: usize = 16;

/// Hard cap on captured stdout+stderr bytes for one job.
///
/// A runaway producer (`yes`, a binary dump, a build with a runaway warning)
/// would otherwise grow the per-job line vector without bound. Once the cap is
/// exceeded the oldest lines are dropped, so the most recent output (the tail
/// shown by `Event::Exited` and the shaping pipeline) survives. Normal local
/// developer commands stay far below this and are unaffected; override in
/// [`Config::max_capture_bytes`] for smaller budgets or tests.
pub const MAX_CAPTURE_BYTES: usize = 16 * 1024 * 1024;

/// Id of a job returned as [`Outcome::Running`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JobId(pub u64);

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
