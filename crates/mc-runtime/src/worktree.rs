//! Isolated workspaces for `implement` tasks (PLAN.md §21.3.2).
//!
//! A task gets a detached git worktree of the session root at `HEAD`, or a scratch copy of the root when the root
//! is not a git repository (or git is missing, or the repository has no commit yet). Git is run with an argument
//! array, no prompts and an empty hooks directory. Nothing here touches the parent workspace.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// Most files a scratch copy may hold.
const SCRATCH_MAX_FILES: usize = 20_000;
/// Most bytes a scratch copy may hold.
const SCRATCH_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Directories a scratch copy leaves out.
const SCRATCH_SKIP: [&str; 4] = [".git", "target", "node_modules", ".mc"];

static NEXT: AtomicU64 = AtomicU64::new(0);

/// How a task workspace was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceKind {
    /// A detached `git worktree` of the session root at `HEAD`.
    Git,
    /// A plain copy of the session root (not a git repository, or git was unavailable).
    Scratch,
}

/// A created task workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Checkout {
    /// What the child's tools are rooted at: the checkout, plus the session root's offset inside the repository.
    pub root: PathBuf,
    /// The directory to remove on cleanup.
    pub checkout: PathBuf,
    /// The repository top-level, for `git worktree remove`.
    pub git_top: Option<PathBuf>,
    pub kind: WorkspaceKind,
    /// The branch `HEAD` was on (`None` when detached or not a repository).
    pub branch: Option<String>,
    pub base_commit: Option<String>,
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    git_with(dir, &[], args)
}

fn git_with(dir: &Path, config: &[String], args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    for entry in config {
        command.arg("-c").arg(entry);
    }
    let output = command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn base_dir() -> PathBuf {
    std::env::temp_dir().join("mc-tasks")
}

fn unique(key: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() % 1_000_000_000_000);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let key: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(24)
        .collect();
    format!("{}-{nanos}-{n}-{key}", std::process::id())
}

/// Creates the workspace for task `key`. Prefers a git worktree; any git failure falls back to a scratch copy.
pub(crate) fn create(root: &Path, key: &str) -> Result<Checkout, String> {
    let dest = base_dir().join(unique(key));
    fs::create_dir_all(base_dir()).map_err(|e| format!("create the task workspace folder: {e}"))?;
    if let Some(checkout) = create_git(root, &dest) {
        return Ok(checkout);
    }
    create_scratch(root, &dest)
}

fn create_git(root: &Path, dest: &Path) -> Option<Checkout> {
    let top = PathBuf::from(git(root, &["rev-parse", "--show-toplevel"])?);
    let commit = git(&top, &["rev-parse", "--verify", "HEAD"])?;
    let prefix = git(root, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let branch = git(&top, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty());
    // An empty hooks directory keeps repository hooks (post-checkout) from running.
    let hooks = base_dir().join("no-hooks");
    fs::create_dir_all(&hooks).ok()?;
    let config = [format!("core.hooksPath={}", hooks.display())];
    let dest_text = dest.to_str()?;
    git_with(
        &top,
        &config,
        &["worktree", "add", "--detach", "--quiet", dest_text, "HEAD"],
    )?;
    let prefix = prefix.trim_matches('/');
    let child_root = if prefix.is_empty() {
        dest.to_path_buf()
    } else {
        dest.join(prefix)
    };
    if !child_root.is_dir() {
        let _ = remove_git(&top, dest);
        return None;
    }
    Some(Checkout {
        root: child_root,
        checkout: dest.to_path_buf(),
        git_top: Some(top),
        kind: WorkspaceKind::Git,
        branch,
        base_commit: Some(commit),
    })
}

fn create_scratch(root: &Path, dest: &Path) -> Result<Checkout, String> {
    fs::create_dir_all(dest).map_err(|e| format!("create the task workspace: {e}"))?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    if let Err(error) = copy_tree(root, dest, &mut files, &mut bytes) {
        let _ = fs::remove_dir_all(dest);
        return Err(error);
    }
    Ok(Checkout {
        root: dest.to_path_buf(),
        checkout: dest.to_path_buf(),
        git_top: None,
        kind: WorkspaceKind::Scratch,
        branch: None,
        base_commit: None,
    })
}

fn copy_tree(from: &Path, to: &Path, files: &mut usize, bytes: &mut u64) -> Result<(), String> {
    let entries = fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read {}: {e}", from.display()))?;
        let name = entry.file_name();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let target = to.join(&name);
        if kind.is_dir() {
            if SCRATCH_SKIP.iter().any(|skip| name == *skip) {
                continue;
            }
            fs::create_dir_all(&target).map_err(|e| format!("create {}: {e}", target.display()))?;
            copy_tree(&entry.path(), &target, files, bytes)?;
        } else if kind.is_file() {
            *files += 1;
            *bytes += entry.metadata().map_err(|e| e.to_string())?.len();
            if *files > SCRATCH_MAX_FILES || *bytes > SCRATCH_MAX_BYTES {
                return Err(format!(
                    "the workspace is too large to copy for an implement task (limit {SCRATCH_MAX_FILES} files, {} MiB)",
                    SCRATCH_MAX_BYTES / (1024 * 1024)
                ));
            }
            fs::copy(entry.path(), &target).map_err(|e| format!("copy {}: {e}", entry.path().display()))?;
        }
        // Symlinks are not followed or copied: a link must not lead the child back into the parent.
    }
    Ok(())
}

fn remove_git(top: &Path, checkout: &Path) -> Result<(), String> {
    if let Some(text) = checkout.to_str() {
        let _ = git(top, &["worktree", "remove", "--force", text]);
    }
    if checkout.exists() {
        fs::remove_dir_all(checkout).map_err(|e| format!("remove {}: {e}", checkout.display()))?;
    }
    let _ = git(top, &["worktree", "prune"]);
    Ok(())
}

/// Removes a task workspace. A workspace that is already gone is fine.
pub(crate) fn remove(checkout: &Path, git_top: Option<&Path>) -> Result<(), String> {
    match git_top {
        Some(top) => remove_git(top, checkout),
        None => match fs::remove_dir_all(checkout) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("remove {}: {error}", checkout.display())),
        },
    }
}
