//! Error types for `mc-settings`.

use std::io;
use std::path::PathBuf;

/// Result type for `mc-settings`.
pub type Result<T> = std::result::Result<T, SettingsError>;

/// Errors produced by path resolution, settings parsing/validation, credential lookup and persistence.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// I/O failure at a settings or storage path.
    #[error("I/O error at {path:?}: {source}")]
    Io {
        /// File or directory involved in the operation.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// The on-disk TOML could not be parsed.
    #[error("failed to parse settings TOML at {path:?}: {source}")]
    Parse {
        /// File that failed to parse.
        path: PathBuf,
        /// Underlying TOML error.
        #[source]
        source: toml::de::Error,
    },

    /// The settings document could not be serialized.
    #[error("failed to serialize settings TOML: {0}")]
    Serialize(#[from] toml::ser::Error),

    /// The document parsed but failed a semantic validation rule.
    #[error("invalid settings: {0}")]
    Validation(String),

    /// A writer supplied a revision older than the one on disk.
    #[error("stale settings revision: expected {expected}, found {actual}")]
    RevisionConflict {
        /// Revision the writer believed was current.
        expected: u64,
        /// Revision actually found on disk.
        actual: u64,
    },

    /// A credential reference could not be resolved to a secret.
    #[error("credential `{reference}` could not be resolved: {reason}")]
    Credential {
        /// Reference that failed to resolve.
        reference: String,
        /// Why resolution failed.
        reason: String,
    },

    /// A project id was not safe to use as a directory name.
    #[error("invalid project id `{0}`")]
    InvalidProjectId(String),
}
