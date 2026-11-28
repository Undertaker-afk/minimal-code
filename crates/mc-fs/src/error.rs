use std::fmt;
use std::path::PathBuf;

use mc_core::{ErrorKind, PathKey};
use thiserror::Error;

/// Detected text encoding of a file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FileEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
}

impl fmt::Display for FileEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 (BOM)",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Utf32Le => "UTF-32 LE",
            Self::Utf32Be => "UTF-32 BE",
        };
        f.write_str(name)
    }
}

/// Errors produced by workspace file-system operations.
#[derive(Debug, Error)]
pub enum FsError {
    #[error("path '{path}' escapes workspace root")]
    PathEscape { path: String },

    #[error("path '{path}' is not a regular file")]
    NotRegularFile { path: PathBuf },

    #[error("workspace root '{path}' is not a directory")]
    InvalidRoot { path: PathBuf },

    #[error("file not found: {path}")]
    NotFound { path: String },

    #[error("ambiguous path suffix '{query}'; candidates: {}", format_candidates(candidates))]
    Ambiguous { query: String, candidates: Vec<PathKey> },

    #[error("protected path '{path}': {reason}")]
    Protected { path: PathKey, reason: String },

    #[error("file '{path}' is too large ({size} bytes; limit is {max_bytes} bytes)")]
    TooLarge { path: PathKey, size: u64, max_bytes: u64 },

    #[error("file '{path}' appears to be binary ({reason})")]
    BinaryFile { path: PathKey, reason: String },

    #[error("file '{path}' uses unsupported encoding {encoding}; convert to UTF-8 to edit")]
    UnsupportedEncoding { path: PathKey, encoding: FileEncoding },

    #[error("invalid glob pattern '{pattern}': {source}")]
    InvalidGlob {
        pattern: String,
        #[source]
        source: globset::Error,
    },

    #[error("invalid path '{path}': {reason}")]
    InvalidPath { path: String, reason: String },

    #[error("i/o error on '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl FsError {
    /// Map this error to the shared [`ErrorKind`] taxonomy when applicable.
    pub fn error_kind(&self) -> Option<ErrorKind> {
        match self {
            Self::Protected { .. } => Some(ErrorKind::Protected),
            Self::NotFound { .. } => Some(ErrorKind::FileNotFound),
            Self::Io { .. } => Some(ErrorKind::WriteFailed),
            _ => None,
        }
    }
}

fn format_candidates(candidates: &[PathKey]) -> String {
    candidates.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(", ")
}
