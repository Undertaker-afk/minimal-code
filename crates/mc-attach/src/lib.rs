//! Typed, bounded user inputs for one turn (PLAN.md §22.1.2 item 7).
//!
//! A client supplies [`UserInput`] values in order. [`validate_turn`] resolves file references through the
//! `mc-fs` workspace path policy, sniffs image formats from magic bytes, enforces every configured limit with a
//! typed error that names the limit and the actual value, and refuses images when the target model lacks the
//! capability. Validation is pure with respect to the workspace: nothing is written.

mod error;
mod image;

use std::fs::File;
use std::io::Read;
use std::path::Path;

use base64::Engine;
use mc_fs::{AccessPolicy, FsConfig, WorkspaceFs};

pub use error::{AttachmentError, Capability, FileRefError};
pub use image::ImageInfo;

/// One typed piece of a user turn, in submission order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserInput {
    /// Plain prompt text.
    Text(String),
    /// A workspace file reference, resolved through the `mc-fs` path policy and attached as UTF-8 text.
    File { path: String },
    /// An image read from a workspace file, resolved through the same path policy.
    Image { path: String },
    /// An inline image (paste/drop). `name` is a display label used in errors, never a format hint.
    ImageBytes { name: String, bytes: Vec<u8> },
}

impl UserInput {
    /// A short human label for error messages; no path policy is applied here.
    pub fn label(&self) -> &str {
        match self {
            Self::Text(_) => "text input",
            Self::File { path } | Self::Image { path } => path,
            Self::ImageBytes { name, .. } => name,
        }
    }
}

/// Resource limits for one turn. All limits are inclusive maxima.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachmentLimits {
    /// Maximum bytes in any single file or inline image.
    pub max_file_bytes: u64,
    /// Maximum combined bytes over every file and image in the turn (text is not counted).
    pub max_total_bytes: u64,
    /// Maximum number of images in the turn.
    pub max_images: u32,
    /// Maximum image width in pixels.
    pub max_image_width: u32,
    /// Maximum image height in pixels.
    pub max_image_height: u32,
}

impl Default for AttachmentLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 4 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
            max_images: 4,
            // PLAN.md §20.7: images are resized to a 1456 px long side on paste.
            max_image_width: 1456,
            max_image_height: 1456,
        }
    }
}

/// Capabilities of the model that will receive the turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaCaps {
    /// Model id, named in [`AttachmentError::Unsupported`].
    pub model: String,
    pub vision: bool,
}

impl MediaCaps {
    pub fn new(model: impl Into<String>, vision: bool) -> Self {
        Self {
            model: model.into(),
            vision,
        }
    }
}

/// A validated, base64-encoded image ready for the provider encoder in `mc-llm`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAttachment {
    /// Display label from the input, used only in diagnostics.
    pub label: String,
    pub media_type: String,
    /// Standard base64 of the raw image bytes (no data-URL prefix; the provider encoder adds it).
    pub data: String,
    pub width: u32,
    pub height: u32,
}

/// The result of validating a turn. Text and file contents are assembled in submission order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedTurn {
    /// Prompt text, including labelled file contents.
    pub text: String,
    pub images: Vec<ImageAttachment>,
    /// Combined bytes of all files and images.
    pub total_bytes: u64,
}

/// Validate `inputs` against `limits` and `caps`, resolving every path inside `root`.
///
/// Returns at the first refusal. A model without vision is refused before any file is read, so an unsupported
/// attachment can never be silently dropped after its bytes enter the turn.
pub fn validate_turn(
    root: &Path,
    inputs: &[UserInput],
    limits: &AttachmentLimits,
    caps: &MediaCaps,
) -> Result<ValidatedTurn, AttachmentError> {
    if inputs
        .iter()
        .any(|input| matches!(input, UserInput::Image { .. } | UserInput::ImageBytes { .. }))
        && !caps.vision
    {
        return Err(AttachmentError::Unsupported {
            capability: Capability::Vision,
            model: caps.model.clone(),
        });
    }

    let fs = WorkspaceFs::with_config(
        root,
        FsConfig {
            max_file_bytes: limits.max_file_bytes,
            ..FsConfig::default()
        },
    )?;

    let mut text_parts = Vec::new();
    let mut images = Vec::new();
    let mut total_bytes = 0u64;

    for input in inputs {
        match input {
            UserInput::Text(text) => text_parts.push(text.clone()),
            UserInput::File { path } => {
                let resolved = fs.resolve_existing_file(path, AccessPolicy::WorkspaceOnly)?;
                // Check our own limit before mc-fs's default one so the error names *our* configured limit.
                let size = metadata_size(&resolved.abs_path)?;
                if size > limits.max_file_bytes {
                    return Err(AttachmentError::FileTooLarge {
                        path: resolved.key.0,
                        actual: size,
                        limit: limits.max_file_bytes,
                    });
                }
                let read = fs.read_file_with_policy(path, AccessPolicy::WorkspaceOnly)?;
                total_bytes = add_bytes(total_bytes, read.meta.size, limits)?;
                text_parts.push(format!("[attached file: {}]\n{}", resolved.key.0, read.text));
            }
            UserInput::Image { path } => {
                let resolved = fs.resolve_existing_file(path, AccessPolicy::WorkspaceOnly)?;
                let label = resolved.key.0.clone();
                let bytes = read_bounded(&resolved.abs_path, &label, limits.max_file_bytes)?;
                push_image(&mut images, &mut total_bytes, label, &bytes, limits)?;
            }
            UserInput::ImageBytes { name, bytes } => {
                let label = if name.trim().is_empty() {
                    "pasted image".to_owned()
                } else {
                    name.clone()
                };
                push_image(&mut images, &mut total_bytes, label, bytes, limits)?;
            }
        }
    }

    Ok(ValidatedTurn {
        text: text_parts.join("\n\n"),
        images,
        total_bytes,
    })
}

/// Convenience entry point using the default limits.
pub fn validate(root: &Path, inputs: &[UserInput], caps: &MediaCaps) -> Result<ValidatedTurn, AttachmentError> {
    validate_turn(root, inputs, &AttachmentLimits::default(), caps)
}

fn add_bytes(total: u64, size: u64, limits: &AttachmentLimits) -> Result<u64, AttachmentError> {
    let actual = total.saturating_add(size);
    if actual > limits.max_total_bytes {
        return Err(AttachmentError::TotalTooLarge {
            actual,
            limit: limits.max_total_bytes,
        });
    }
    Ok(actual)
}

fn push_image(
    images: &mut Vec<ImageAttachment>,
    total_bytes: &mut u64,
    label: String,
    bytes: &[u8],
    limits: &AttachmentLimits,
) -> Result<(), AttachmentError> {
    let actual_count = images.len() as u32 + 1;
    if actual_count > limits.max_images {
        return Err(AttachmentError::TooManyImages {
            actual: actual_count,
            limit: limits.max_images,
        });
    }
    let size = bytes.len() as u64;
    if size > limits.max_file_bytes {
        return Err(AttachmentError::FileTooLarge {
            path: label,
            actual: size,
            limit: limits.max_file_bytes,
        });
    }
    *total_bytes = add_bytes(*total_bytes, size, limits)?;
    let info = image::sniff(&label, bytes)?;
    if info.width > limits.max_image_width || info.height > limits.max_image_height {
        return Err(AttachmentError::ImageTooLarge {
            label,
            actual_width: info.width,
            actual_height: info.height,
            limit_width: limits.max_image_width,
            limit_height: limits.max_image_height,
        });
    }
    images.push(ImageAttachment {
        label,
        media_type: info.media_type.to_owned(),
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
        width: info.width,
        height: info.height,
    });
    Ok(())
}

fn metadata_size(path: &Path) -> Result<u64, AttachmentError> {
    std::fs::metadata(path)
        .map(|meta| meta.len())
        .map_err(|source| FileRefError::Io {
            path: path.to_string_lossy().into_owned(),
            message: source.to_string(),
        })
        .map_err(AttachmentError::File)
}

/// Read at most `limit + 1` bytes so an oversized file is reported, never allocated in full.
fn read_bounded(path: &Path, label: &str, limit: u64) -> Result<Vec<u8>, AttachmentError> {
    let stated = metadata_size(path)?;
    if stated > limit {
        return Err(AttachmentError::FileTooLarge {
            path: label.to_owned(),
            actual: stated,
            limit,
        });
    }
    let file = File::open(path).map_err(|source| FileRefError::Io {
        path: path.to_string_lossy().into_owned(),
        message: source.to_string(),
    })?;
    let mut bytes = Vec::with_capacity((stated as usize).min(usize::try_from(limit).unwrap_or(usize::MAX)));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| FileRefError::Io {
            path: path.to_string_lossy().into_owned(),
            message: source.to_string(),
        })?;
    if bytes.len() as u64 > limit {
        return Err(AttachmentError::FileTooLarge {
            path: label.to_owned(),
            actual: bytes.len() as u64,
            limit,
        });
    }
    Ok(bytes)
}
