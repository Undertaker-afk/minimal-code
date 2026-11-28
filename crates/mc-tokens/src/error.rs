//! Error types for `mc-tokens`.

use std::io;
use std::path::PathBuf;

/// Result type for `mc-tokens`.
pub type Result<T> = std::result::Result<T, TokenError>;

/// Errors produced by token counting, model registry parsing, or ledger I/O.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    /// I/O failure while reading or writing a registry/ledger file.
    #[error("I/O error at {path:?}: {source}")]
    Io {
        /// File involved in the operation, when known.
        path: Option<PathBuf>,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// TOML parse failure for a model registry.
    #[error("failed to parse model registry TOML: {0}")]
    TomlParse(#[from] toml::de::Error),

    /// JSON serialization/deserialization failure for ledger events.
    #[error("ledger JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// A model id was not found in the registry.
    #[error("unknown model `{0}`")]
    UnknownModel(String),

    /// A tokenizer name in the registry is unsupported.
    #[error("unsupported tokenizer `{0}`")]
    UnsupportedTokenizer(String),

    /// A registry entry is semantically invalid.
    #[error("invalid model registry: {0}")]
    InvalidRegistry(String),
}

impl TokenError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: Some(path.into()),
            source,
        }
    }
}
