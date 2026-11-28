use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use mc_core::PathKey;
use tempfile::NamedTempFile;
use xxhash_rust::xxh3::xxh3_64;

use crate::encoding::FileMeta;
use crate::error::FsError;

/// Options controlling atomic file writes.
#[derive(Clone, Debug)]
pub struct AtomicWriteOptions {
    /// Create missing parent directories before writing (default: `true`).
    pub create_parents: bool,
    /// Backoff delays between retries when Windows reports a sharing/lock violation.
    pub sharing_retry_delays: Vec<Duration>,
}

impl Default for AtomicWriteOptions {
    fn default() -> Self {
        Self {
            create_parents: true,
            sharing_retry_delays: vec![
                Duration::from_millis(10),
                Duration::from_millis(20),
                Duration::from_millis(40),
                Duration::from_millis(80),
                Duration::from_millis(150),
            ],
        }
    }
}

/// Strategy actually used to persist the write.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WriteStrategy {
    /// Standard path: same-dir temp file → write → fsync → rename.
    AtomicRename,
    /// Fallback on persistent Windows sharing violation: backup copy → in-place write → fsync.
    InPlaceWithBackup,
}

/// Result of a successful write operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteResult {
    pub path: PathKey,
    pub meta: FileMeta,
    pub strategy: WriteStrategy,
}

/// Atomically write `bytes` to `target`:
/// same-dir temp file → write → fsync → preserve permissions → rename.
///
/// On Windows sharing/lock violations, retries with `options.sharing_retry_delays` and then
/// falls back to an in-place write guarded by a backup copy in the same directory.
pub fn atomic_write(
    target: &Path,
    bytes: &[u8],
    options: &AtomicWriteOptions,
) -> Result<(FileMeta, WriteStrategy), FsError> {
    let parent = target.parent().ok_or_else(|| FsError::InvalidPath {
        path: target.to_string_lossy().into_owned(),
        reason: "target path has no parent directory".to_owned(),
    })?;

    if options.create_parents {
        fs::create_dir_all(parent).map_err(|source| FsError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let existing_perms = match fs::metadata(target) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                return Err(FsError::NotRegularFile {
                    path: target.to_path_buf(),
                });
            }
            Some(meta.permissions())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(FsError::Io {
                path: target.to_path_buf(),
                source,
            });
        }
    };

    let mut temp = NamedTempFile::new_in(parent).map_err(|source| FsError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    let temp_path = temp.path().to_path_buf();
    {
        let file = temp.as_file_mut();
        file.write_all(bytes).map_err(|source| FsError::Io {
            path: temp_path.clone(),
            source,
        })?;
        file.flush().map_err(|source| FsError::Io {
            path: temp_path.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| FsError::Io {
            path: temp_path.clone(),
            source,
        })?;
        if let Some(perms) = existing_perms {
            file.set_permissions(perms).map_err(|source| FsError::Io {
                path: temp_path,
                source,
            })?;
        }
    }

    let mut retries = options.sharing_retry_delays.iter();
    loop {
        match temp.persist(target) {
            Ok(_) => {
                sync_parent_dir(parent);
                let meta = collect_written_meta(target, bytes)?;
                return Ok((meta, WriteStrategy::AtomicRename));
            }
            Err(err) => {
                if is_sharing_violation(&err.error, target) {
                    if let Some(&delay) = retries.next() {
                        std::thread::sleep(delay);
                        temp = err.file;
                        continue;
                    }
                    // Retries exhausted: drop temp file and fall back to in-place write with backup.
                    drop(err.file);
                    let meta = in_place_write_with_backup(target, parent, bytes)?;
                    return Ok((meta, WriteStrategy::InPlaceWithBackup));
                }
                return Err(FsError::Io {
                    path: target.to_path_buf(),
                    source: err.error,
                });
            }
        }
    }
}

fn in_place_write_with_backup(target: &Path, parent: &Path, bytes: &[u8]) -> Result<FileMeta, FsError> {
    // Copy existing file contents into a same-directory backup file and fsync it first.
    let mut backup = NamedTempFile::new_in(parent).map_err(|source| FsError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    let bak_tmp_path = backup.path().to_path_buf();
    {
        let mut src = File::open(target).map_err(|source| FsError::Io {
            path: target.to_path_buf(),
            source,
        })?;
        io::copy(&mut src, backup.as_file_mut()).map_err(|source| FsError::Io {
            path: bak_tmp_path.clone(),
            source,
        })?;
        backup.as_file_mut().flush().map_err(|source| FsError::Io {
            path: bak_tmp_path.clone(),
            source,
        })?;
        backup.as_file().sync_all().map_err(|source| FsError::Io {
            path: bak_tmp_path,
            source,
        })?;
    }

    // Keep the backup on disk (closing its handle) until the in-place write succeeds.
    let (_handle, backup_path) = backup.keep().map_err(|e| FsError::Io {
        path: parent.to_path_buf(),
        source: e.error,
    })?;

    let write_res = (|| -> io::Result<()> {
        let mut dst = OpenOptions::new().write(true).truncate(true).open(target)?;
        dst.write_all(bytes)?;
        dst.flush()?;
        dst.sync_all()?;
        Ok(())
    })();

    match write_res {
        Ok(()) => {
            let _ = fs::remove_file(&backup_path);
            collect_written_meta(target, bytes)
        }
        Err(source) => {
            // Attempt best-effort restore from the backup if the in-place write failed mid-way.
            if let Ok(mut bak_src) = File::open(&backup_path)
                && let Ok(mut dst) = OpenOptions::new().write(true).truncate(true).open(target)
                && io::copy(&mut bak_src, &mut dst).is_ok()
            {
                let _ = dst.flush();
                let _ = dst.sync_all();
                let _ = fs::remove_file(&backup_path);
            }
            Err(FsError::Io {
                path: target.to_path_buf(),
                source,
            })
        }
    }
}

fn collect_written_meta(target: &Path, bytes: &[u8]) -> Result<FileMeta, FsError> {
    let os_meta = fs::metadata(target).map_err(|source| FsError::Io {
        path: target.to_path_buf(),
        source,
    })?;
    Ok(FileMeta {
        mtime: os_meta.modified().ok(),
        size: bytes.len() as u64,
        hash64: xxh3_64(bytes),
    })
}

fn is_sharing_violation(err: &io::Error, target: &Path) -> bool {
    #[cfg(windows)]
    {
        // ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33),
        // or ERROR_ACCESS_DENIED (5) when replacing a non-readonly file held open without FILE_SHARE_DELETE.
        match err.raw_os_error() {
            Some(32 | 33) => true,
            Some(5) => fs::metadata(target)
                .map(|m| !m.permissions().readonly())
                .unwrap_or(false),
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (err, target);
        false
    }
}

fn sync_parent_dir(parent: &Path) {
    #[cfg(unix)]
    {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = parent;
    }
}
