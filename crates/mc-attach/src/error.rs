//! Typed failures for attachment validation. Every limit error names both the configured limit and the actual
//! value so a client can show an actionable message without parsing text.

use mc_fs::FsError;
use thiserror::Error;

/// A workspace file could not be resolved or read under the mc-fs path policy.
///
/// This is a small, cloneable mirror of [`FsError`]: path-policy failures stay typed at the session boundary
/// (which needs `Clone + PartialEq + Eq`) without leaking `std::io::Error` into public session errors.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum FileRefError {
    #[error("path '{path}' escapes the workspace root")]
    Escape { path: String },
    #[error("file not found: {path}")]
    NotFound { path: String },
    #[error("path '{path}' is not a regular file")]
    NotRegularFile { path: String },
    #[error("invalid workspace root: {path}")]
    InvalidRoot { path: String },
    #[error("invalid path '{path}': {reason}")]
    InvalidPath { path: String, reason: String },
    #[error("file '{path}' uses unsupported encoding {encoding}; convert it to UTF-8")]
    UnsupportedEncoding { path: String, encoding: String },
    #[error("file '{path}' appears to be binary: {reason}")]
    Binary { path: String, reason: String },
    #[error("i/o error on '{path}': {message}")]
    Io { path: String, message: String },
}

impl From<FsError> for FileRefError {
    fn from(error: FsError) -> Self {
        match error {
            FsError::PathEscape { path } => Self::Escape { path },
            FsError::NotFound { path } => Self::NotFound { path },
            FsError::NotRegularFile { path } => Self::NotRegularFile {
                path: path.to_string_lossy().into_owned(),
            },
            FsError::InvalidRoot { path } => Self::InvalidRoot {
                path: path.to_string_lossy().into_owned(),
            },
            FsError::InvalidPath { path, reason } => Self::InvalidPath { path, reason },
            FsError::UnsupportedEncoding { path, encoding } => Self::UnsupportedEncoding {
                path: path.0,
                encoding: encoding.to_string(),
            },
            FsError::BinaryFile { path, reason } => Self::Binary { path: path.0, reason },
            FsError::Ambiguous { query, candidates } => Self::InvalidPath {
                path: query,
                reason: format!(
                    "ambiguous; candidates: {}",
                    candidates
                        .iter()
                        .map(|key| key.0.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
            FsError::Protected { path, reason } => Self::InvalidPath {
                path: path.0,
                reason: format!("protected: {reason}"),
            },
            FsError::TooLarge { path, size, max_bytes } => Self::InvalidPath {
                path: path.0,
                reason: format!("too large ({size} bytes; limit {max_bytes})"),
            },
            FsError::InvalidGlob { pattern, source } => Self::InvalidPath {
                path: pattern,
                reason: source.to_string(),
            },
            FsError::Io { path, source } => Self::Io {
                path: path.to_string_lossy().into_owned(),
                message: source.to_string(),
            },
        }
    }
}

impl From<FsError> for AttachmentError {
    fn from(error: FsError) -> Self {
        Self::File(error.into())
    }
}

/// Model capabilities that gate an attachment before it is sent.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Error)]
pub enum Capability {
    #[error("vision")]
    Vision,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vision => "vision",
        }
    }
}

/// Why a turn's attachments were refused. No variant panics on client input.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum AttachmentError {
    #[error("file '{path}' is {actual} bytes; the per-file limit is {limit} bytes")]
    FileTooLarge { path: String, actual: u64, limit: u64 },

    #[error("attachments total {actual} bytes; the total limit is {limit} bytes")]
    TotalTooLarge { actual: u64, limit: u64 },

    #[error("turn has {actual} images; the image-count limit is {limit}")]
    TooManyImages { actual: u32, limit: u32 },

    #[error("image '{label}' is {actual_width}x{actual_height} px; the pixel limit is {limit_width}x{limit_height} px")]
    ImageTooLarge {
        label: String,
        actual_width: u32,
        actual_height: u32,
        limit_width: u32,
        limit_height: u32,
    },

    #[error("image '{label}' has no supported signature (expected PNG, JPEG, GIF or WebP magic bytes)")]
    UnsupportedImageFormat { label: String },

    #[error("image '{label}' has a malformed {format} header: {reason}")]
    MalformedImage {
        label: String,
        format: &'static str,
        reason: &'static str,
    },

    #[error("model '{model}' does not support {capability}; the attachment was not sent")]
    Unsupported { capability: Capability, model: String },

    #[error("workspace file rejected: {0}")]
    File(#[from] FileRefError),
}
