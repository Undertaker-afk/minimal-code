//! Argument-array Git calls for the host integration service.
//!
//! Ambient `GIT_*` variables are removed. Prompts, the system and global config,
//! and repository hooks are disabled. The command never pushes, fetches, or
//! resets. This matches the task-worktree posture in `mc-runtime`: detached
//! `git worktree add`, an empty hooks directory, and no edits to the caller's index.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use mc_review::CommitOid;

use crate::error::{Error, Result};
use crate::types::parse_oid;

const READ_ONLY_GIT: &[&str] = &[
    "status",
    "diff",
    "rev-parse",
    "log",
    "show",
    "rev-list",
    "merge-base",
    "cat-file",
    "ls-files",
    "grep",
    "blame",
    "version",
];

const DENIED_CHECK_ARGS: &[&str] = &[
    "--ext-diff",
    "--textconv",
    "--no-index",
    "--output",
    "-o",
    "--exec",
    "--upload-pack",
    "--receive-pack",
];

#[derive(Clone, Debug)]
pub(crate) struct Git {
    pub hooks: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorktreeEntry {
    pub path: PathBuf,
    pub head: Option<CommitOid>,
    pub branch: Option<String>,
    pub detached: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatusEntry {
    pub xy: [u8; 2],
    pub path: String,
}

impl StatusEntry {
    pub(crate) fn conflicted(&self) -> bool {
        self.xy[0] == b'U' || self.xy[1] == b'U' || self.xy == *b"AA" || self.xy == *b"DD"
    }
}

impl Git {
    pub(crate) fn new(hooks: PathBuf) -> Self {
        Self { hooks }
    }

    pub(crate) fn output(&self, cwd: &Path, args: &[&str]) -> Result<Output> {
        self.output_stdin(cwd, args, None)
    }

    pub(crate) fn output_stdin(&self, cwd: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Output> {
        self.output_with_config(cwd, &[], args, stdin)
    }

    pub(crate) fn output_with_config(
        &self,
        cwd: &Path,
        extra_config: &[&str],
        args: &[&str],
        stdin: Option<&[u8]>,
    ) -> Result<Output> {
        let mut cmd = Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        let hooks = hooks_config(&self.hooks);
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null_device())
            .env("GIT_MERGE_AUTOEDIT", "no")
            .env("LC_ALL", "C");
        cmd.arg("--no-pager")
            .arg("-c")
            .arg("color.ui=false")
            .arg("-c")
            .arg("core.quotepath=false")
            .arg("-c")
            .arg("advice.detachedHead=false")
            .arg("-c")
            .arg("commit.gpgsign=false")
            .arg("-c")
            .arg("tag.gpgsign=false")
            .arg("-c")
            .arg("core.autocrlf=false")
            .arg("-c")
            .arg("core.fsmonitor=")
            .arg("-c")
            .arg("diff.external=")
            .arg("-c")
            .arg("maintenance.auto=false")
            .arg("-c")
            .arg("safe.directory=*")
            .arg("-c")
            .arg(hooks)
            .arg("-c")
            .arg("filter.lfs.required=false")
            .arg("-c")
            .arg("filter.lfs.smudge=")
            .arg("-c")
            .arg("filter.lfs.clean=")
            .arg("-c")
            .arg("filter.lfs.process=");
        for cfg in extra_config {
            cmd.arg("-c").arg(cfg);
        }
        cmd.arg("-C")
            .arg(cwd)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match stdin {
            Some(bytes) => {
                cmd.stdin(Stdio::piped());
                let mut child = cmd.spawn()?;
                if let Some(mut pipe) = child.stdin.take() {
                    pipe.write_all(bytes)?;
                }
                Ok(child.wait_with_output()?)
            }
            None => {
                cmd.stdin(Stdio::null());
                Ok(cmd.output()?)
            }
        }
    }

    pub(crate) fn text(&self, cwd: &Path, args: &[&str]) -> Result<String> {
        let out = self.output(cwd, args)?;
        if !out.status.success() {
            return Err(self.fail(args, &out));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    pub(crate) fn fail(&self, args: &[&str], out: &Output) -> Error {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Error::Git {
            args: args.join(" "),
            message: if stderr.is_empty() { stdout } else { stderr },
        }
    }

    pub(crate) fn repo_identity(&self, repo: &Path) -> Result<(PathBuf, PathBuf)> {
        let meta = std::fs::metadata(repo).map_err(|err| Error::InvalidRepo {
            path: repo.to_path_buf(),
            reason: err.to_string(),
        })?;
        if !meta.is_dir() {
            return Err(Error::InvalidRepo {
                path: repo.to_path_buf(),
                reason: "path is not a directory".to_owned(),
            });
        }
        let common = self.text(repo, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let top = self.text(repo, &["rev-parse", "--path-format=absolute", "--show-toplevel"])?;
        if common.is_empty() || top.is_empty() {
            return Err(Error::InvalidRepo {
                path: repo.to_path_buf(),
                reason: "could not resolve the repository".to_owned(),
            });
        }
        Ok((PathBuf::from(top), PathBuf::from(common)))
    }

    pub(crate) fn canonical_branch(&self, repo: &Path, reference: &str) -> Result<String> {
        if reference.trim().is_empty() || reference.bytes().any(|b| b.is_ascii_control() || b == b' ') {
            return Err(Error::InvalidRef {
                reference: reference.to_owned(),
                reason: "branch name is empty or contains whitespace or control characters".to_owned(),
            });
        }
        let full = self.text(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--symbolic-full-name",
                "--end-of-options",
                reference,
            ],
        )?;
        if !full.starts_with("refs/heads/") || full.contains("..") || full.ends_with(".lock") {
            return Err(Error::InvalidRef {
                reference: reference.to_owned(),
                reason: format!("integration target must be a local branch, got `{full}`"),
            });
        }
        Ok(full)
    }

    pub(crate) fn resolve_commit(&self, repo: &Path, reference: &str) -> Result<CommitOid> {
        if reference.trim().is_empty() || reference.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
            return Err(Error::InvalidRef {
                reference: reference.to_owned(),
                reason: "reference is empty or contains a newline".to_owned(),
            });
        }
        let peeled = format!("{reference}^{{commit}}");
        let text = self.text(repo, &["rev-parse", "--verify", "--end-of-options", &peeled])?;
        parse_oid(&text)
    }

    pub(crate) fn ref_exists(&self, repo: &Path, reference: &str) -> Result<bool> {
        let out = self.output(repo, &["rev-parse", "--verify", "--end-of-options", reference])?;
        Ok(out.status.success())
    }

    pub(crate) fn is_ancestor(&self, repo: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
        let out = self.output(repo, &["merge-base", "--is-ancestor", ancestor, descendant])?;
        if out.status.success() {
            Ok(true)
        } else if out.status.code() == Some(1) {
            Ok(false)
        } else {
            Err(self.fail(&["merge-base", "--is-ancestor", ancestor, descendant], &out))
        }
    }

    pub(crate) fn status(&self, cwd: &Path) -> Result<Vec<StatusEntry>> {
        let out = self.output(cwd, &["status", "--porcelain=v1", "-z", "-uall"])?;
        if !out.status.success() {
            return Err(self.fail(&["status", "--porcelain=v1", "-z", "-uall"], &out));
        }
        parse_status_z(&out.stdout)
    }

    pub(crate) fn worktrees(&self, repo: &Path) -> Result<Vec<WorktreeEntry>> {
        let out = self.output(repo, &["worktree", "list", "--porcelain", "-z"])?;
        if !out.status.success() {
            return Err(self.fail(&["worktree", "list", "--porcelain", "-z"], &out));
        }
        parse_worktrees_z(&out.stdout)
    }

    pub(crate) fn checkout_of(&self, repo: &Path, branch: &str) -> Result<Option<WorktreeEntry>> {
        let found = self
            .worktrees(repo)?
            .into_iter()
            .find(|entry| entry.branch.as_deref() == Some(branch));
        Ok(found)
    }

    pub(crate) fn log_range(
        &self,
        repo: &Path,
        base: &str,
        head: &str,
    ) -> Result<Vec<(CommitOid, Vec<CommitOid>, String)>> {
        let range = format!("{base}..{head}");
        let out = self.output(repo, &["log", "--reverse", "--format=%H%x1f%P%x1f%s%x1e", &range])?;
        if !out.status.success() {
            return Err(self.fail(&["log", "--reverse", &range], &out));
        }
        parse_log(&out.stdout)
    }

    /// Create-only ref update. Fails when `reference` already exists.
    pub(crate) fn create_ref(&self, repo: &Path, reference: &str, oid: &str) -> Result<()> {
        let script = format!("create {reference} {oid}\n");
        let out = self.output_stdin(repo, &["update-ref", "--stdin"], Some(script.as_bytes()))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.fail(&["update-ref", "--stdin", "create", reference], &out))
        }
    }

    /// Compare-and-swap. Fails when the ref is not currently `old`.
    pub(crate) fn compare_and_swap(&self, repo: &Path, reference: &str, new_oid: &str, old_oid: &str) -> Result<()> {
        let out = self.output(repo, &["update-ref", reference, new_oid, old_oid])?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.fail(&["update-ref", reference, new_oid, old_oid], &out))
        }
    }

    pub(crate) fn delete_ref(&self, repo: &Path, reference: &str, old_oid: &str) -> Result<()> {
        let out = self.output(repo, &["update-ref", "-d", reference, old_oid])?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.fail(&["update-ref", "-d", reference, old_oid], &out))
        }
    }

    pub(crate) fn add_detached_worktree(&self, repo: &Path, dest: &Path, commit: &str) -> Result<()> {
        if dest.exists() {
            return Err(Error::OccupiedPath {
                path: dest.to_path_buf(),
            });
        }
        if dest.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(Error::OccupiedPath {
                path: dest.to_path_buf(),
            });
        }
        let dest_text = path_arg(dest)?;
        let out = self.output(repo, &["worktree", "add", "--detach", "--quiet", &dest_text, commit])?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.fail(&["worktree", "add", "--detach", "--quiet", &dest_text, commit], &out))
        }
    }

    /// Removes a clean worktree. A dirty worktree is left in place.
    pub(crate) fn remove_worktree(&self, repo: &Path, dest: &Path) -> Result<()> {
        let dest_text = path_arg(dest)?;
        let out = self.output(repo, &["worktree", "remove", &dest_text])?;
        if out.status.success() {
            return Ok(());
        }
        Err(self.fail(&["worktree", "remove", &dest_text], &out))
    }

    /// Forcefully removes a worktree, used only on explicit `force_abort`.
    pub(crate) fn remove_worktree_force(&self, repo: &Path, dest: &Path) -> Result<()> {
        let dest_text = path_arg(dest)?;
        let out = self.output(repo, &["worktree", "remove", "--force", &dest_text])?;
        if out.status.success() {
            return Ok(());
        }
        Err(self.fail(&["worktree", "remove", "--force", &dest_text], &out))
    }

    fn committer_config(&self, worktree: &Path) -> Vec<&'static str> {
        let mut cfg = Vec::new();
        let has_name = self
            .text(worktree, &["config", "--get", "user.name"])
            .is_ok_and(|s| !s.is_empty());
        let has_email = self
            .text(worktree, &["config", "--get", "user.email"])
            .is_ok_and(|s| !s.is_empty());
        if !has_name {
            cfg.push("user.name=minimal-code");
        }
        if !has_email {
            cfg.push("user.email=mc@local");
        }
        cfg
    }

    pub(crate) fn cherry_pick(&self, worktree: &Path, commit: &str) -> Result<Output> {
        let cfg = self.committer_config(worktree);
        self.output_with_config(worktree, &cfg, &["cherry-pick", "--no-edit", commit], None)
    }

    pub(crate) fn cherry_pick_continue(&self, worktree: &Path) -> Result<Output> {
        let mut cfg = self.committer_config(worktree);
        cfg.push("core.editor=true");
        self.output_with_config(worktree, &cfg, &["cherry-pick", "--continue"], None)
    }

    pub(crate) fn cherry_pick_skip(&self, worktree: &Path) -> Result<Output> {
        let cfg = self.committer_config(worktree);
        self.output_with_config(worktree, &cfg, &["cherry-pick", "--skip"], None)
    }

    pub(crate) fn has_staged_changes(&self, worktree: &Path) -> Result<bool> {
        let out = self.output(worktree, &["diff", "--cached", "--quiet"])?;
        match out.status.code() {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            _ => Err(self.fail(&["diff", "--cached", "--quiet"], &out)),
        }
    }

    pub(crate) fn fast_forward(&self, checkout: &Path, candidate: &str) -> Result<()> {
        let out = self.output(checkout, &["merge", "--ff-only", candidate])?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.fail(&["merge", "--ff-only", candidate], &out))
        }
    }

    pub(crate) fn validate_check(&self, args: &[String]) -> Result<()> {
        let Some(command) = args.first() else {
            return Err(Error::CheckRejected {
                reason: "check argv is empty".to_owned(),
            });
        };
        if !READ_ONLY_GIT.contains(&command.as_str()) {
            return Err(Error::CheckRejected {
                reason: format!("`{command}` is not a read-only git command; shell checks need the sandbox"),
            });
        }
        for arg in args {
            if arg.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r')
                || arg.starts_with("-c")
                || arg.starts_with("--config")
                || arg.starts_with("--git-dir")
                || arg.starts_with("--work-tree")
                || arg.starts_with("--exec-path")
                || (arg.starts_with("-o") && command != "log")
            {
                return Err(Error::CheckRejected {
                    reason: format!("argument `{arg}` is not allowed in a check"),
                });
            }
            if DENIED_CHECK_ARGS
                .iter()
                .any(|denied| arg == denied || arg.starts_with(&format!("{denied}=")))
            {
                return Err(Error::CheckRejected {
                    reason: format!("argument `{arg}` is not allowed in a check"),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn read_only(&self, cwd: &Path, args: &[String]) -> Result<Output> {
        self.validate_check(args)?;
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        self.output(cwd, &borrowed)
    }
}

fn null_device() -> &'static str {
    if cfg!(windows) { "nul" } else { "/dev/null" }
}

fn hooks_config(hooks: &Path) -> String {
    let text = hooks.to_string_lossy().replace('\\', "/");
    format!("core.hooksPath={text}")
}

fn path_arg(path: &Path) -> Result<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        Error::InvalidRequest(format!(
            "path `{}` is not valid Unicode; Git on this host receives arguments as Unicode",
            path.display()
        ))
    })
}

fn parse_status_z(bytes: &[u8]) -> Result<Vec<StatusEntry>> {
    let mut entries = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let Some(nul) = rest.iter().position(|b| *b == 0) else {
            break;
        };
        let record = &rest[..nul];
        rest = &rest[nul + 1..];
        if record.is_empty() {
            continue;
        }
        if record.len() < 4 {
            return Err(Error::Parse {
                context: "git status --porcelain -z".to_owned(),
                message: format!("short record `{}`", String::from_utf8_lossy(record)),
            });
        }
        let xy = [record[0], record[1]];
        let path = String::from_utf8_lossy(&record[3..]).to_string();
        let renamed = xy[0] == b'R' || xy[0] == b'C' || xy[1] == b'R' || xy[1] == b'C';
        if renamed {
            let Some(nul) = rest.iter().position(|b| *b == 0) else {
                return Err(Error::Parse {
                    context: "git status --porcelain -z".to_owned(),
                    message: "rename record is missing the destination path".to_owned(),
                });
            };
            let dest = String::from_utf8_lossy(&rest[..nul]).to_string();
            rest = &rest[nul + 1..];
            entries.push(StatusEntry { xy, path: dest });
            let _ = path;
        } else {
            entries.push(StatusEntry { xy, path });
        }
    }
    Ok(entries)
}

fn parse_worktrees_z(bytes: &[u8]) -> Result<Vec<WorktreeEntry>> {
    let mut entries = Vec::new();
    let mut current = WorktreeEntry {
        path: PathBuf::new(),
        head: None,
        branch: None,
        detached: false,
    };
    let mut saw_path = false;
    for part in bytes.split(|b| *b == 0) {
        if part.is_empty() {
            if saw_path {
                entries.push(current);
                current = WorktreeEntry {
                    path: PathBuf::new(),
                    head: None,
                    branch: None,
                    detached: false,
                };
                saw_path = false;
            }
            continue;
        }
        let line = String::from_utf8_lossy(part);
        if let Some(path) = line.strip_prefix("worktree ") {
            current.path = PathBuf::from(path);
            saw_path = true;
        } else if let Some(head) = line.strip_prefix("HEAD ") {
            current.head = CommitOid::parse(head.trim());
        } else if let Some(branch) = line.strip_prefix("branch ") {
            current.branch = Some(branch.to_owned());
        } else if line == "detached" || line == "detached HEAD" {
            current.detached = true;
        }
    }
    if saw_path {
        entries.push(current);
    }
    Ok(entries)
}

fn parse_log(bytes: &[u8]) -> Result<Vec<(CommitOid, Vec<CommitOid>, String)>> {
    let text = String::from_utf8_lossy(bytes);
    let mut commits = Vec::new();
    for record in text.split('\u{1e}') {
        let record = record.trim();
        if record.is_empty() {
            continue;
        }
        let mut fields = record.split('\u{1f}');
        let oid = parse_oid(fields.next().unwrap_or(""))?;
        let parents = fields
            .next()
            .unwrap_or("")
            .split_whitespace()
            .map(parse_oid)
            .collect::<Result<Vec<_>>>()?;
        let summary = fields.next().unwrap_or("").trim().to_owned();
        commits.push((oid, parents, summary));
    }
    Ok(commits)
}

#[cfg(test)]
mod tests {
    use super::{parse_status_z, parse_worktrees_z};

    #[test]
    fn porcelain_keeps_spaces_and_conflicts() {
        let raw = b" M dir with spaces/file.txt\0UU a.txt\0R  old name.txt\0new name.txt\0";
        let entries = parse_status_z(raw).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "dir with spaces/file.txt");
        assert!(!entries[0].conflicted());
        assert!(entries[1].conflicted());
        assert_eq!(entries[2].path, "new name.txt");
    }

    #[test]
    fn worktree_list_splits_on_nul() {
        let raw = b"worktree C:/repo with space\0HEAD aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\0branch refs/heads/main\0\0worktree C:/other\0HEAD bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\0detached\0\0";
        let entries = parse_worktrees_z(raw).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].branch.as_deref(), Some("refs/heads/main"));
        assert!(entries[1].detached);
        assert_eq!(entries[1].path, PathBuf::from("C:/other"));
    }

    use std::path::PathBuf;
}
