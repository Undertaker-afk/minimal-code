//! Durable integration journal under the Git common directory.
//!
//! Each operation is one JSON file. Promotion writes `promoting` before it
//! touches the target ref, then `promoted` only after the ref matches the
//! candidate. Recovery reads this file and the live refs. It does not infer
//! success from the journal alone.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use mc_review::ReviewLimits;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::types::{CheckResult, Phase, PromoteMethod};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Record {
    pub operation_id: String,
    pub request_id: Option<String>,
    pub phase: Phase,
    pub task_id: String,
    pub task_branch: Option<String>,
    pub target_ref: String,
    pub expected_target: String,
    pub task_base: String,
    pub task_head: String,
    pub source_commits: Vec<String>,
    #[serde(default)]
    pub next_commit: usize,
    #[serde(default)]
    pub last_head: Option<String>,
    pub worktree: PathBuf,
    pub integrate_ref: String,
    pub candidate: Option<String>,
    pub conflicted_paths: Vec<String>,
    /// Read-only git checks requested with the operation. Results land in `checks`.
    pub planned_checks: Vec<Vec<String>>,
    pub checks: Vec<CheckResult>,
    pub approved: bool,
    pub ref_updated: bool,
    pub method: Option<PromoteMethod>,
    pub limits: ReviewLimits,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Reservation {
    pub operation_id: String,
    pub task_id: String,
    pub task_base: String,
    pub task_head: String,
    pub target_ref: String,
    pub expected_target: String,
    pub source_commits: Vec<String>,
    pub worktree: PathBuf,
    pub explicit_worktree: bool,
}

pub(crate) struct FileLock {
    path: PathBuf,
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) fn lock_file(path: PathBuf) -> Result<FileLock> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                return Ok(FileLock { path });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if stale(&path) {
                    let _ = fs::remove_file(&path);
                } else if Instant::now() >= deadline {
                    return Err(Error::LockBusy { path });
                } else {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn stale(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    modified.elapsed().unwrap_or(Duration::ZERO) > Duration::from_secs(120) || modified > SystemTime::now()
}

pub(crate) fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path)?;
    }
    Ok(())
}

/// Writes `value` only when `path` does not exist.
///
/// Returns `false` when another caller already reserved the path.
pub(crate) fn create_new_json<T: Serialize>(path: &Path, value: &T) -> Result<bool> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(&bytes)?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.into()),
    }
}
