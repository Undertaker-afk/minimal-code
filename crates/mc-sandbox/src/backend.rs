//! The seam between callers and a concrete sandbox (PLAN.md §19.3).
//!
//! Callers (`mc-exec`, `mc-tools`) only see [`SandboxBackend`] and [`SandboxChild`]. The heel backend implements
//! them today. A second backend, for example **crabpot** (a port of Anthropic's sandbox-runtime for Windows: a
//! separate sandbox user plus WFP filters, one-time admin install), can implement the same two traits and be
//! selected where the backend is built, with no change to callers. See `docs/sandbox.md`.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::policy::LaunchContext;
use crate::status::Guarantee;

/// Why a sandbox could not start or a command could not be launched in it. Never silently ignored: a sandboxed
/// run that hits this fails.
#[derive(Debug)]
pub enum SandboxError {
    /// The sandbox cannot run here (unsupported OS or kernel, missing privilege, backend not built in).
    Unavailable(String),
    /// The sandbox runs but this command could not be started in it.
    Launch(String),
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => write!(
                f,
                "the sandbox is not available ({why}); the command was not run. Switch sandbox mode to unsandboxed to run without it"
            ),
            Self::Launch(why) => write!(f, "could not start the command in the sandbox: {why}"),
        }
    }
}

impl std::error::Error for SandboxError {}

/// One command to start inside the sandbox.
#[derive(Debug)]
pub struct LaunchRequest<'a> {
    /// Program to execute (absolute path preferred).
    pub program: &'a Path,
    /// Its arguments.
    pub args: &'a [OsString],
    /// Working directory; inside the workspace.
    pub cwd: &'a Path,
    /// The complete environment, already scrubbed by the caller.
    pub env: &'a [(OsString, OsString)],
    /// What to tell the user if this command reaches for an unlisted host.
    pub context: LaunchContext,
}

/// A running command inside a sandbox. Dropping it must not leave the process behind.
pub trait SandboxChild: Send {
    /// Host process id.
    fn id(&self) -> u32;
    /// The child's stdin, once.
    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>>;
    /// The child's stdout, once.
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;
    /// The child's stderr, once.
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;
    /// The exit code when the process has ended.
    fn try_wait(&mut self) -> io::Result<Option<i32>>;
    /// Kill the process and everything it started.
    fn kill(&mut self) -> io::Result<()>;
}

/// A sandbox that can start commands. Implementations are shared between jobs and threads.
pub trait SandboxBackend: Send + Sync + fmt::Debug {
    /// Short backend name for status lines (`heel`).
    fn name(&self) -> &'static str;

    /// What this backend guarantees once it is up: [`Guarantee::Jailed`] for a real sandbox.
    fn guarantee(&self) -> Guarantee;

    /// A directory the sandboxed command can read and the host can write, for per-command helper files (the
    /// Windows shell script). Not the workspace.
    fn scratch_dir(&self) -> &Path;

    /// Start `request` inside the sandbox.
    fn spawn(&self, request: LaunchRequest<'_>) -> Result<Box<dyn SandboxChild>, SandboxError>;
}

/// The backend used when the `heel` feature is off: always unavailable.
#[derive(Debug)]
pub struct Unavailable {
    reason: String,
    scratch: PathBuf,
}

impl Unavailable {
    /// A backend that fails every launch with `reason`.
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            scratch: PathBuf::new(),
        }
    }
}

impl SandboxBackend for Unavailable {
    fn name(&self) -> &'static str {
        "unavailable"
    }

    fn guarantee(&self) -> Guarantee {
        Guarantee::RulesOnly
    }

    fn scratch_dir(&self) -> &Path {
        &self.scratch
    }

    fn spawn(&self, _request: LaunchRequest<'_>) -> Result<Box<dyn SandboxChild>, SandboxError> {
        Err(SandboxError::Unavailable(self.reason.clone()))
    }
}
