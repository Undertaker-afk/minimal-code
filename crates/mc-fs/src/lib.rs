//! Workspace file system: path policy, protected paths, atomic writes, encodings,
//! generated-file detection, external-change detection, and unique-suffix resolution.

mod atomic;
mod encoding;
mod error;
mod generated;
mod path;
mod protected;

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use mc_core::PathKey;
use xxhash_rust::xxh3::xxh3_64;

pub use atomic::{AtomicWriteOptions, WriteResult, WriteStrategy, atomic_write};
pub use encoding::{
    BINARY_SNIFF_LEN, DEFAULT_MAX_FILE_BYTES, Eol, FileMeta, ReadResult, convert_utf16_to_utf8, decode_editable_bytes,
};
pub use error::{FileEncoding, FsError};
pub use generated::{GeneratedConfig, GeneratedDetector, GeneratedReason};
pub use path::{AccessPolicy, ResolvedPath, strip_verbatim_prefix, to_slash_string};
pub use protected::ProtectedConfig;

use generated::GENERATED_HEADER_MAX_BYTES;
use protected::ProtectedMatcher;

/// Result of comparing an on-disk file against previously stored [`FileMeta`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalChange {
    /// Content on disk still matches the stored `(size, hash64)`.
    Unchanged,
    /// File content on disk changed externally.
    Modified { current: FileMeta },
    /// File no longer exists on disk.
    Deleted,
}

/// Top-level configuration for [`WorkspaceFs`].
#[derive(Clone, Debug)]
pub struct FsConfig {
    /// Maximum readable file size in bytes (default: 4 MiB).
    pub max_file_bytes: u64,
    /// Paths protected against writes (default: `.git/`, `.mc/`).
    pub protected: ProtectedConfig,
    /// Generated-file detection rules.
    pub generated: GeneratedConfig,
    /// Atomic write behaviour.
    pub atomic_write: AtomicWriteOptions,
}

impl Default for FsConfig {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            protected: ProtectedConfig::default(),
            generated: GeneratedConfig::default(),
            atomic_write: AtomicWriteOptions::default(),
        }
    }
}

/// Workspace-scoped file-system boundary enforcing path policy, protected paths,
/// encoding checks, atomic writes, generated-file detection, and external-change checks.
#[derive(Clone, Debug)]
pub struct WorkspaceFs {
    root: PathBuf,
    config: FsConfig,
    protected: ProtectedMatcher,
    generated: GeneratedDetector,
}

impl WorkspaceFs {
    /// Create a [`WorkspaceFs`] anchored at `root` with default configuration.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, FsError> {
        Self::with_config(root, FsConfig::default())
    }

    /// Create a [`WorkspaceFs`] anchored at `root` with custom [`FsConfig`].
    pub fn with_config(root: impl AsRef<Path>, config: FsConfig) -> Result<Self, FsError> {
        let canonical_root = path::canonicalise_root(root.as_ref())?;
        let protected = ProtectedMatcher::compile(&config.protected)?;
        let generated = GeneratedDetector::new(&config.generated)?;
        Ok(Self {
            root: canonical_root,
            config,
            protected,
            generated,
        })
    }

    /// Canonicalised workspace root path (with `\\?\` stripped on Windows).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Current configuration.
    pub fn config(&self) -> &FsConfig {
        &self.config
    }

    /// Resolve a model-supplied path against the workspace root without requiring the target to exist.
    pub fn resolve_path(&self, raw: &str, policy: AccessPolicy) -> Result<ResolvedPath, FsError> {
        path::resolve_path(&self.root, raw, policy)
    }

    /// Resolve a model-supplied path to an existing regular file.
    pub fn resolve_existing_file(&self, raw: &str, policy: AccessPolicy) -> Result<ResolvedPath, FsError> {
        path::resolve_existing_file(&self.root, raw, policy)
    }

    /// Resolve an exact workspace path or a unique path-component suffix across the workspace.
    pub fn resolve_suffix(&self, query: &str) -> Result<PathKey, FsError> {
        path::resolve_suffix(&self.root, query)
    }

    /// Return the refusal reason if `key` is protected from writes.
    pub fn is_protected(&self, key: &PathKey) -> Option<&str> {
        self.protected.check(key)
    }

    /// Verify that `key` is writable under the configured protected-path rules.
    pub fn check_writable(&self, key: &PathKey) -> Result<(), FsError> {
        if let Some(reason) = self.protected.check(key) {
            return Err(FsError::Protected {
                path: key.clone(),
                reason: reason.to_owned(),
            });
        }
        Ok(())
    }

    /// Read an editable UTF-8 file inside the workspace.
    pub fn read_file(&self, raw: &str) -> Result<ReadResult, FsError> {
        self.read_file_with_policy(raw, AccessPolicy::WorkspaceOnly)
    }

    /// Read an editable UTF-8 file using an explicit [`AccessPolicy`].
    pub fn read_file_with_policy(&self, raw: &str, policy: AccessPolicy) -> Result<ReadResult, FsError> {
        let resolved = self.resolve_existing_file(raw, policy)?;
        encoding::read_editable_file(&resolved.abs_path, resolved.key, self.config.max_file_bytes)
    }

    /// Atomically write `bytes` to a workspace-relative path, enforcing path and protection policies.
    pub fn write_file(&self, raw: &str, bytes: &[u8]) -> Result<WriteResult, FsError> {
        self.write_file_with_policy(raw, bytes, AccessPolicy::WorkspaceOnly)
    }

    /// Atomically write `bytes` using an explicit [`AccessPolicy`], still enforcing protected-path rules.
    pub fn write_file_with_policy(
        &self,
        raw: &str,
        bytes: &[u8],
        policy: AccessPolicy,
    ) -> Result<WriteResult, FsError> {
        if raw.ends_with('/') || raw.ends_with('\\') {
            return Err(FsError::InvalidPath {
                path: raw.to_owned(),
                reason: "write target cannot end with a directory separator".to_owned(),
            });
        }
        let resolved = self.resolve_path(raw, policy)?;
        self.check_writable(&resolved.key)?;
        let (meta, strategy) = atomic::atomic_write(&resolved.abs_path, bytes, &self.config.atomic_write)?;
        Ok(WriteResult {
            path: resolved.key,
            meta,
            strategy,
        })
    }

    /// Walk visible directory entries, respecting parent and nested ignore files.
    pub fn list_directory(&self, raw: &str, policy: AccessPolicy, max_depth: usize) -> Result<ignore::Walk, FsError> {
        let resolved = self.resolve_path(raw, policy)?;
        let dir = resolved.abs_path;
        if !fs::metadata(&dir)
            .map_err(|source| FsError::Io {
                path: dir.clone(),
                source,
            })?
            .is_dir()
        {
            return Err(FsError::InvalidPath {
                path: raw.to_owned(),
                reason: "expected a directory".into(),
            });
        }
        let mut builder = ignore::WalkBuilder::new(&dir);
        builder
            .hidden(true)
            .git_ignore(true)
            .git_global(false)
            .git_exclude(false)
            .ignore(true)
            .require_git(false)
            .parents(true)
            .follow_links(false)
            .max_depth(Some(max_depth));
        Ok(builder.build())
    }

    pub fn delete_file_with_policy(&self, raw: &str, policy: AccessPolicy) -> Result<(), FsError> {
        let path = self.resolve_existing_file(raw, policy)?;
        self.check_writable(&path.key)?;
        fs::remove_file(&path.abs_path).map_err(|source| FsError::Io {
            path: path.abs_path,
            source,
        })
    }

    pub fn rename_file_with_policy(&self, from: &str, to: &str, policy: AccessPolicy) -> Result<(), FsError> {
        let from = self.resolve_existing_file(from, policy)?;
        let to = self.resolve_path(to, policy)?;
        self.check_writable(&from.key)?;
        self.check_writable(&to.key)?;
        if to.abs_path.try_exists().map_err(|source| FsError::Io {
            path: to.abs_path.clone(),
            source,
        })? {
            return Err(FsError::Io {
                path: to.abs_path,
                source: io::ErrorKind::AlreadyExists.into(),
            });
        }
        fs::rename(&from.abs_path, &to.abs_path).map_err(|source| FsError::Io {
            path: to.abs_path,
            source,
        })
    }

    /// Check whether an on-disk file changed externally compared to `expected` [`FileMeta`].
    pub fn check_external_change(&self, raw: &str, expected: &FileMeta) -> Result<ExternalChange, FsError> {
        let resolved = self.resolve_path(raw, AccessPolicy::WorkspaceOnly)?;
        let os_meta = match fs::metadata(&resolved.abs_path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ExternalChange::Deleted),
            Err(source) => {
                return Err(FsError::Io {
                    path: resolved.abs_path,
                    source,
                });
            }
        };
        if !os_meta.file_type().is_file() {
            return Err(FsError::NotRegularFile {
                path: resolved.abs_path,
            });
        }

        let cur_size = os_meta.len();
        if cur_size > self.config.max_file_bytes {
            return Err(FsError::TooLarge {
                path: resolved.key,
                size: cur_size,
                max_bytes: self.config.max_file_bytes,
            });
        }

        let file = File::open(&resolved.abs_path).map_err(|source| FsError::Io {
            path: resolved.abs_path.clone(),
            source,
        })?;
        let mut bytes = Vec::with_capacity(cur_size as usize);
        file.take(self.config.max_file_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|source| FsError::Io {
                path: resolved.abs_path,
                source,
            })?;

        if (bytes.len() as u64) > self.config.max_file_bytes {
            return Err(FsError::TooLarge {
                path: resolved.key,
                size: bytes.len() as u64,
                max_bytes: self.config.max_file_bytes,
            });
        }

        let cur_hash = xxh3_64(&bytes);
        let actual_size = bytes.len() as u64;
        if actual_size == expected.size && cur_hash == expected.hash64 {
            Ok(ExternalChange::Unchanged)
        } else {
            Ok(ExternalChange::Modified {
                current: FileMeta {
                    mtime: os_meta.modified().ok(),
                    size: actual_size,
                    hash64: cur_hash,
                },
            })
        }
    }

    /// Detect whether `raw` is a generated file (by lockfile name, configured glob, or header marker).
    pub fn detect_generated(&self, raw: &str) -> Result<Option<GeneratedReason>, FsError> {
        let resolved = self.resolve_existing_file(raw, AccessPolicy::WorkspaceOnly)?;
        if let Some(reason) = self.generated.detect_path(&resolved.key) {
            return Ok(Some(reason));
        }

        let file = File::open(&resolved.abs_path).map_err(|source| FsError::Io {
            path: resolved.abs_path.clone(),
            source,
        })?;
        let mut buf = Vec::with_capacity(GENERATED_HEADER_MAX_BYTES);
        file.take(GENERATED_HEADER_MAX_BYTES as u64)
            .read_to_end(&mut buf)
            .map_err(|source| FsError::Io {
                path: resolved.abs_path,
                source,
            })?;

        // Only scan valid UTF-8 (or UTF-8 BOM) prefixes for text markers.
        let content = buf.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&buf);
        if content.contains(&0) {
            return Ok(None);
        }
        let Ok(header) = std::str::from_utf8(content) else {
            return Ok(None);
        };
        Ok(self.generated.detect_content(header))
    }
}
