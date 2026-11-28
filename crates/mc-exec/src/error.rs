use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::JobId;

/// Failure from [`crate::Session`].
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// More than [`crate::MAX_LIVE_JOBS`] processes are still running.
    TooManyJobs {
        live: usize,
        max: usize,
    },
    UnknownJob(JobId),
    BadNotify {
        pattern: String,
        message: String,
    },
    BadCwd(PathBuf),
    EmptyCommand,
    /// No `pwsh`/`powershell` (Windows) or `sh`/`bash` (elsewhere) was found.
    ShellNotFound,
    Pty(String),
    /// Ctrl-C then a hard kill did not reap the process in time.
    KillTimeout(JobId),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(err) => write!(f, "{err}"),
            Error::TooManyJobs { live, max } => {
                write!(f, "too many live jobs ({live} of {max})")
            }
            Error::UnknownJob(id) => write!(f, "unknown job {id}"),
            Error::BadNotify { pattern, message } => {
                write!(f, "bad notify pattern {pattern:?}: {message}")
            }
            Error::BadCwd(path) => write!(f, "cwd is not a directory: {}", path.display()),
            Error::EmptyCommand => write!(f, "empty command"),
            Error::ShellNotFound => write!(f, "no usable shell found"),
            Error::Pty(message) => write!(f, "pty: {message}"),
            Error::KillTimeout(id) => write!(f, "timed out killing job {id}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err)
    }
}
