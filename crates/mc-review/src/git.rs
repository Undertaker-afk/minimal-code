//! Controlled, read-only Git invocations and bounded diff parsing.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{RefRole, Result, ReviewError};
use crate::types::{
    CommitOid, DiffReview, FileChangeKind, PatchTruncationReason, ReviewLimits, ReviewRequest, ReviewSummary,
    ReviewedFile, RevisionMetadata, RevisionPair,
};

/// Files with a blob larger than this (and > per-file byte limit * 4) are diffed
/// individually so their child process can be terminated immediately at the cap.
const GIANT_BLOB_MIN_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug)]
struct RawEntry {
    old_oid: String,
    new_oid: String,
    kind: FileChangeKind,
    similarity: Option<u8>,
    old_path: Option<String>,
    new_path: Option<String>,
}

#[derive(Clone, Debug)]
struct NumstatEntry {
    is_binary: bool,
    added_lines: usize,
    removed_lines: usize,
    old_path: Option<String>,
    new_path: Option<String>,
}

#[derive(Clone, Debug)]
struct DiffEntry {
    old_oid: String,
    new_oid: String,
    kind: FileChangeKind,
    similarity: Option<u8>,
    old_path: Option<String>,
    new_path: Option<String>,
    is_binary: bool,
    added_lines: usize,
    removed_lines: usize,
}

impl DiffEntry {
    fn display_path(&self) -> &str {
        self.new_path.as_deref().or(self.old_path.as_deref()).unwrap_or("")
    }

    fn path_pair(&self) -> (Option<&str>, Option<&str>) {
        (self.old_path.as_deref(), self.new_path.as_deref())
    }
}

#[derive(Default)]
struct BoundedPatch {
    text: String,
    lines: usize,
    truncated: bool,
    reason: Option<PatchTruncationReason>,
}

/// Inspects `request.base` and `request.head` as immutable commits in `request.repo_path`.
pub fn inspect(request: &ReviewRequest) -> Result<DiffReview> {
    validate_limits(&request.limits)?;
    let repo_root = resolve_repo_root(&request.repo_path)?;

    let base_oid = resolve_commit(&repo_root, RefRole::Base, &request.base)?;
    let head_oid = resolve_commit(&repo_root, RefRole::Head, &request.head)?;

    let base = read_commit_metadata(&repo_root, &base_oid, &request.base)?;
    let head = read_commit_metadata(&repo_root, &head_oid, &request.head)?;
    let merge_base = find_merge_base(&repo_root, &base_oid, &head_oid)?;

    let same_commit = base.oid == head.oid;
    let same_tree = base.tree_oid == head.tree_oid;

    let revisions = RevisionPair {
        base,
        head,
        merge_base,
        same_commit,
        same_tree,
    };

    let entries = if same_tree {
        Vec::new()
    } else {
        read_changed_entries(&repo_root, &base_oid, &head_oid, &request.limits)?
    };

    let total_files = entries.len();
    let total_added_lines = entries.iter().map(|e| e.added_lines).sum();
    let total_removed_lines = entries.iter().map(|e| e.removed_lines).sum();
    let binary_files = entries.iter().filter(|e| e.is_binary).count();

    let selected_len = entries.len().min(request.limits.max_files);
    let selected = &entries[..selected_len];

    let mut patches = collect_bounded_patches(&repo_root, &base_oid, &head_oid, &entries, selected, &request.limits)?;

    // Enforce max_total_patch_bytes deterministically in entry order.
    let mut remaining_total = request.limits.max_total_patch_bytes;
    let mut files = Vec::with_capacity(selected_len);
    for (entry, patch) in selected.iter().zip(patches.drain(..)) {
        let bounded = apply_total_byte_budget(patch, remaining_total, &request.limits);
        let patch_bytes = bounded.text.len();
        remaining_total = remaining_total.saturating_sub(patch_bytes);

        files.push(ReviewedFile {
            path: entry.display_path().to_owned(),
            old_path: entry.old_path.clone(),
            new_path: entry.new_path.clone(),
            kind: entry.kind,
            similarity: entry.similarity,
            is_binary: entry.is_binary,
            added_lines: entry.added_lines,
            removed_lines: entry.removed_lines,
            patch: bounded.text,
            patch_bytes,
            patch_lines: bounded.lines,
            truncated: bounded.truncated,
            truncation_reason: bounded.reason,
        });
    }

    let returned_files = files.len();
    let files_truncated = total_files > returned_files;
    let any_truncated = files_truncated || files.iter().any(|f| f.truncated);
    let total_patch_bytes = files.iter().map(|f| f.patch_bytes).sum();

    Ok(DiffReview {
        repo_root,
        revisions,
        limits: request.limits.clone(),
        summary: ReviewSummary {
            total_files,
            returned_files,
            files_truncated,
            any_truncated,
            total_added_lines,
            total_removed_lines,
            total_patch_bytes,
            binary_files,
        },
        files,
    })
}

fn validate_limits(limits: &ReviewLimits) -> Result<()> {
    if let Some(pct) = limits.rename_threshold
        && pct > 100
    {
        return Err(ReviewError::InvalidLimits(format!(
            "rename_threshold must be 0..=100, got {pct}"
        )));
    }
    Ok(())
}

/// Builds a strictly read-only `git` command with environment isolation.
fn git_command(repo_path: &Path) -> Command {
    let mut cmd = Command::new("git");

    // Strip any ambient GIT_* overrides from caller environment so repository
    // discovery, index, object dir, external diff, or hooks cannot be hijacked.
    for (key, _) in std::env::vars_os() {
        let key_str = key.to_string_lossy();
        if key_str.starts_with("GIT_") {
            cmd.env_remove(&key);
        }
    }

    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("LC_ALL", "C");

    cmd.arg("--no-pager")
        .arg("-c")
        .arg("color.ui=false")
        .arg("-c")
        .arg("core.quotepath=false")
        .arg("-c")
        .arg("diff.mnemonicPrefix=false")
        .arg("-c")
        .arg("diff.noprefix=false")
        .arg("-c")
        .arg("diff.relative=false")
        .arg("-C")
        .arg(repo_path);

    cmd
}

fn null_device() -> &'static str {
    if cfg!(windows) { "nul" } else { "/dev/null" }
}

fn run_git_bytes(repo_path: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut cmd = git_command(repo_path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cmd.output()?)
}

fn format_args(args: &[&str]) -> String {
    args.join(" ")
}

fn resolve_repo_root(repo_path: &Path) -> Result<PathBuf> {
    let meta = std::fs::metadata(repo_path).map_err(|err| ReviewError::InvalidRepo {
        path: repo_path.to_path_buf(),
        reason: err.to_string(),
    })?;
    if !meta.is_dir() {
        return Err(ReviewError::InvalidRepo {
            path: repo_path.to_path_buf(),
            reason: "path is not a directory".to_owned(),
        });
    }

    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--is-bare-repository",
        "--git-dir",
    ];
    let out = run_git_bytes(repo_path, &args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(ReviewError::InvalidRepo {
            path: repo_path.to_path_buf(),
            reason: if stderr.is_empty() {
                "not a git repository".to_owned()
            } else {
                stderr
            },
        });
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let is_bare = lines.next().is_some_and(|l| l.trim() == "true");
    let git_dir = lines.next().ok_or_else(|| ReviewError::Parse {
        context: "rev-parse --git-dir".to_owned(),
        message: "missing git-dir output".to_owned(),
    })?;

    if is_bare {
        return Ok(PathBuf::from(git_dir.trim()));
    }

    let top_args = ["rev-parse", "--path-format=absolute", "--show-toplevel"];
    let top_out = run_git_bytes(repo_path, &top_args)?;
    if !top_out.status.success() {
        // Fallback for e.g. invoked inside `.git` directory of a non-bare repo.
        return Ok(PathBuf::from(git_dir.trim()));
    }
    let toplevel = String::from_utf8_lossy(&top_out.stdout).trim().to_owned();
    if toplevel.is_empty() {
        Ok(PathBuf::from(git_dir.trim()))
    } else {
        Ok(PathBuf::from(toplevel))
    }
}

fn resolve_commit(repo_root: &Path, role: RefRole, reference: &str) -> Result<CommitOid> {
    if reference.trim().is_empty() {
        return Err(ReviewError::InvalidRef {
            role,
            reference: reference.to_owned(),
            reason: "reference is empty".to_owned(),
        });
    }
    if reference.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err(ReviewError::InvalidRef {
            role,
            reference: reference.to_owned(),
            reason: "reference contains NUL or newline".to_owned(),
        });
    }

    let peeled = format!("{reference}^{{commit}}");
    let args = ["rev-parse", "--verify", "--end-of-options", &peeled];
    let out = run_git_bytes(repo_root, &args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(ReviewError::InvalidRef {
            role,
            reference: reference.to_owned(),
            reason: if stderr.is_empty() {
                "does not resolve to a commit".to_owned()
            } else {
                stderr
            },
        });
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    CommitOid::parse(&stdout).ok_or_else(|| ReviewError::Parse {
        context: "rev-parse commit oid".to_owned(),
        message: format!("unexpected commit oid `{}`", stdout.trim()),
    })
}

fn read_commit_metadata(repo_root: &Path, oid: &CommitOid, requested_ref: &str) -> Result<RevisionMetadata> {
    let args = [
        "show",
        "-s",
        "--format=%H%x00%h%x00%T%x00%P%x00%an%x00%ae%x00%aI%x00%cn%x00%ce%x00%cI%x00%s",
        oid.as_str(),
        "--",
    ];
    let out = run_git_bytes(repo_root, &args)?;
    if !out.status.success() {
        return Err(ReviewError::GitCommand {
            args: format_args(&args),
            message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }

    let raw = String::from_utf8_lossy(&out.stdout);
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    let fields: Vec<&str> = trimmed.split('\0').collect();
    if fields.len() != 11 {
        return Err(ReviewError::Parse {
            context: "commit metadata".to_owned(),
            message: format!("expected 11 NUL-delimited fields, got {}", fields.len()),
        });
    }

    let parsed_oid = CommitOid::parse(fields[0]).ok_or_else(|| ReviewError::Parse {
        context: "commit metadata oid".to_owned(),
        message: format!("invalid commit oid `{}`", fields[0]),
    })?;
    let mut parent_oids = Vec::new();
    for p in fields[3].split_whitespace() {
        let parent = CommitOid::parse(p).ok_or_else(|| ReviewError::Parse {
            context: "commit metadata parent".to_owned(),
            message: format!("invalid parent oid `{p}`"),
        })?;
        parent_oids.push(parent);
    }

    Ok(RevisionMetadata {
        oid: parsed_oid,
        short_oid: fields[1].to_owned(),
        requested_ref: requested_ref.to_owned(),
        tree_oid: fields[2].to_owned(),
        parent_oids,
        author_name: fields[4].to_owned(),
        author_email: fields[5].to_owned(),
        authored_at: fields[6].to_owned(),
        committer_name: fields[7].to_owned(),
        committer_email: fields[8].to_owned(),
        committed_at: fields[9].to_owned(),
        summary: fields[10].to_owned(),
    })
}

fn find_merge_base(repo_root: &Path, base_oid: &CommitOid, head_oid: &CommitOid) -> Result<Option<CommitOid>> {
    if base_oid == head_oid {
        return Ok(Some(base_oid.clone()));
    }
    let args = ["merge-base", base_oid.as_str(), head_oid.as_str()];
    let out = run_git_bytes(repo_root, &args)?;
    if out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let oid = CommitOid::parse(&stdout).ok_or_else(|| ReviewError::Parse {
            context: "merge-base".to_owned(),
            message: format!("unexpected oid `{}`", stdout.trim()),
        })?;
        Ok(Some(oid))
    } else if out.status.code() == Some(1) {
        // Git exits 1 when commits have no common ancestor.
        Ok(None)
    } else {
        Err(ReviewError::GitCommand {
            args: format_args(&args),
            message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

fn rename_flag(limits: &ReviewLimits) -> String {
    if !limits.detect_renames {
        "--no-renames".to_owned()
    } else if let Some(pct) = limits.rename_threshold {
        format!("-M{pct}%")
    } else {
        "-M".to_owned()
    }
}

fn read_changed_entries(
    repo_root: &Path,
    base_oid: &CommitOid,
    head_oid: &CommitOid,
    limits: &ReviewLimits,
) -> Result<Vec<DiffEntry>> {
    let rename = rename_flag(limits);
    let args = [
        "diff",
        "--raw",
        "--numstat",
        "-z",
        &rename,
        "--no-ext-diff",
        "--no-textconv",
        base_oid.as_str(),
        head_oid.as_str(),
        "--",
    ];
    let out = run_git_bytes(repo_root, &args)?;
    if !out.status.success() {
        return Err(ReviewError::GitCommand {
            args: format_args(&args),
            message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }

    parse_raw_and_numstat(&out.stdout)
}

fn next_nul_slice<'a>(buf: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    if *cursor >= buf.len() {
        return None;
    }
    let rest = &buf[*cursor..];
    match rest.iter().position(|&b| b == 0) {
        Some(pos) => {
            let slice = &rest[..pos];
            *cursor += pos + 1;
            Some(slice)
        }
        None => {
            *cursor = buf.len();
            Some(rest)
        }
    }
}

fn parse_raw_and_numstat(stdout: &[u8]) -> Result<Vec<DiffEntry>> {
    let mut raw_entries = Vec::new();
    let mut numstat_entries = Vec::new();
    let mut cursor = 0usize;

    while let Some(token) = next_nul_slice(stdout, &mut cursor) {
        if token.is_empty() {
            continue;
        }
        if token.starts_with(b":") {
            let header = std::str::from_utf8(token).map_err(|e| ReviewError::Parse {
                context: "git diff --raw header".to_owned(),
                message: e.to_string(),
            })?;
            let parts: Vec<&str> = header[1..].split_whitespace().collect();
            if parts.len() != 5 {
                return Err(ReviewError::Parse {
                    context: "git diff --raw header".to_owned(),
                    message: format!("expected 5 header fields, got `{header}`"),
                });
            }
            let old_oid = parts[2].to_owned();
            let new_oid = parts[3].to_owned();
            let status_str = parts[4];
            let status_char = status_str.chars().next().ok_or_else(|| ReviewError::Parse {
                context: "git diff --raw status".to_owned(),
                message: "empty status".to_owned(),
            })?;
            let similarity = if status_str.len() > 1 {
                status_str[1..].parse::<u8>().ok()
            } else {
                None
            };

            let (kind, has_two_paths) = match status_char {
                'A' => (FileChangeKind::Added, false),
                'M' => (FileChangeKind::Modified, false),
                'D' => (FileChangeKind::Deleted, false),
                'R' => (FileChangeKind::Renamed, true),
                'C' => (FileChangeKind::Copied, true),
                'T' => (FileChangeKind::TypeChanged, false),
                other => {
                    return Err(ReviewError::Parse {
                        context: "git diff --raw status".to_owned(),
                        message: format!("unsupported status `{other}`"),
                    });
                }
            };

            let (old_path, new_path) = if has_two_paths {
                let p1 = next_nul_slice(stdout, &mut cursor).ok_or_else(|| ReviewError::Parse {
                    context: "git diff --raw old path".to_owned(),
                    message: "missing old path".to_owned(),
                })?;
                let p2 = next_nul_slice(stdout, &mut cursor).ok_or_else(|| ReviewError::Parse {
                    context: "git diff --raw new path".to_owned(),
                    message: "missing new path".to_owned(),
                })?;
                (
                    Some(String::from_utf8_lossy(p1).into_owned()),
                    Some(String::from_utf8_lossy(p2).into_owned()),
                )
            } else {
                let p = next_nul_slice(stdout, &mut cursor).ok_or_else(|| ReviewError::Parse {
                    context: "git diff --raw path".to_owned(),
                    message: "missing path".to_owned(),
                })?;
                let path = String::from_utf8_lossy(p).into_owned();
                match kind {
                    FileChangeKind::Added => (None, Some(path)),
                    FileChangeKind::Deleted => (Some(path), None),
                    _ => (Some(path.clone()), Some(path)),
                }
            };

            raw_entries.push(RawEntry {
                old_oid,
                new_oid,
                kind,
                similarity,
                old_path,
                new_path,
            });
        } else {
            let line = String::from_utf8_lossy(token);
            let mut fields = line.splitn(3, '\t');
            let added_str = fields.next().ok_or_else(|| ReviewError::Parse {
                context: "git diff --numstat".to_owned(),
                message: "missing added count".to_owned(),
            })?;
            let removed_str = fields.next().ok_or_else(|| ReviewError::Parse {
                context: "git diff --numstat".to_owned(),
                message: "missing removed count".to_owned(),
            })?;
            let path_field = fields.next().ok_or_else(|| ReviewError::Parse {
                context: "git diff --numstat".to_owned(),
                message: "missing path field".to_owned(),
            })?;

            let is_binary = added_str == "-" && removed_str == "-";
            let (added_lines, removed_lines) = if is_binary {
                (0, 0)
            } else {
                let added = added_str.parse::<usize>().map_err(|e| ReviewError::Parse {
                    context: "git diff --numstat added".to_owned(),
                    message: format!("`{added_str}`: {e}"),
                })?;
                let removed = removed_str.parse::<usize>().map_err(|e| ReviewError::Parse {
                    context: "git diff --numstat removed".to_owned(),
                    message: format!("`{removed_str}`: {e}"),
                })?;
                (added, removed)
            };

            let (old_path, new_path) = if path_field.is_empty() {
                // Rename or copy in `-z` format: `<added>\t<removed>\t\0<old>\0<new>\0`.
                let p1 = next_nul_slice(stdout, &mut cursor).ok_or_else(|| ReviewError::Parse {
                    context: "git diff --numstat old path".to_owned(),
                    message: "missing old path".to_owned(),
                })?;
                let p2 = next_nul_slice(stdout, &mut cursor).ok_or_else(|| ReviewError::Parse {
                    context: "git diff --numstat new path".to_owned(),
                    message: "missing new path".to_owned(),
                })?;
                (
                    Some(String::from_utf8_lossy(p1).into_owned()),
                    Some(String::from_utf8_lossy(p2).into_owned()),
                )
            } else {
                let p = path_field.to_owned();
                (Some(p.clone()), Some(p))
            };

            numstat_entries.push(NumstatEntry {
                is_binary,
                added_lines,
                removed_lines,
                old_path,
                new_path,
            });
        }
    }

    if raw_entries.len() != numstat_entries.len() {
        return Err(ReviewError::Parse {
            context: "git diff --raw --numstat".to_owned(),
            message: format!(
                "entry count mismatch: {} raw vs {} numstat",
                raw_entries.len(),
                numstat_entries.len()
            ),
        });
    }

    let mut combined = Vec::with_capacity(raw_entries.len());
    for (raw, num) in raw_entries.into_iter().zip(numstat_entries) {
        // Sanity check that raw and numstat correspond to the same entry.
        let expected_old = raw.old_path.as_deref().or(raw.new_path.as_deref());
        let expected_new = raw.new_path.as_deref().or(raw.old_path.as_deref());
        if num.old_path.as_deref() != expected_old || num.new_path.as_deref() != expected_new {
            return Err(ReviewError::Parse {
                context: "git diff --raw --numstat alignment".to_owned(),
                message: format!(
                    "path mismatch: raw ({:?}, {:?}) vs numstat ({:?}, {:?})",
                    raw.old_path, raw.new_path, num.old_path, num.new_path
                ),
            });
        }
        combined.push(DiffEntry {
            old_oid: raw.old_oid,
            new_oid: raw.new_oid,
            kind: raw.kind,
            similarity: raw.similarity,
            old_path: raw.old_path,
            new_path: raw.new_path,
            is_binary: num.is_binary,
            added_lines: num.added_lines,
            removed_lines: num.removed_lines,
        });
    }
    Ok(combined)
}

fn is_zero_oid(oid: &str) -> bool {
    oid.bytes().all(|b| b == b'0')
}

fn read_blob_sizes(repo_root: &Path, entries: &[DiffEntry]) -> Result<HashMap<String, u64>> {
    let mut oids = HashSet::new();
    for entry in entries {
        if entry.is_binary {
            continue;
        }
        if !is_zero_oid(&entry.old_oid) {
            oids.insert(entry.old_oid.as_str());
        }
        if !is_zero_oid(&entry.new_oid) {
            oids.insert(entry.new_oid.as_str());
        }
    }
    if oids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut cmd = git_command(repo_root);
    cmd.args(["cat-file", "--batch-check"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        for oid in &oids {
            writeln!(stdin, "{oid}")?;
        }
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(ReviewError::GitCommand {
            args: "cat-file --batch-check".to_owned(),
            message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }

    let mut sizes = HashMap::with_capacity(oids.len());
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut parts = line.split_whitespace();
        let Some(oid) = parts.next() else {
            continue;
        };
        let Some(kind) = parts.next() else {
            continue;
        };
        if kind == "blob"
            && let Some(size_str) = parts.next()
            && let Ok(size) = size_str.parse::<u64>()
        {
            sizes.insert(oid.to_owned(), size);
        }
    }
    Ok(sizes)
}

fn collect_bounded_patches(
    repo_root: &Path,
    base_oid: &CommitOid,
    head_oid: &CommitOid,
    all_entries: &[DiffEntry],
    selected: &[DiffEntry],
    limits: &ReviewLimits,
) -> Result<Vec<BoundedPatch>> {
    if selected.is_empty() {
        return Ok(Vec::new());
    }
    if limits.max_patch_lines_per_file == 0 || limits.max_patch_bytes_per_file == 0 {
        return Ok(selected
            .iter()
            .map(|_| BoundedPatch {
                text: String::new(),
                lines: 0,
                truncated: true,
                reason: Some(if limits.max_patch_lines_per_file == 0 {
                    PatchTruncationReason::MaxLinesPerFile
                } else {
                    PatchTruncationReason::MaxBytesPerFile
                }),
            })
            .collect());
    }
    if limits.max_total_patch_bytes == 0 {
        return Ok(selected
            .iter()
            .map(|_| BoundedPatch {
                text: String::new(),
                lines: 0,
                truncated: true,
                reason: Some(PatchTruncationReason::MaxTotalPatchBytes),
            })
            .collect());
    }

    let blob_sizes = read_blob_sizes(repo_root, selected)?;
    let huge_threshold = (limits.max_patch_bytes_per_file as u64)
        .saturating_mul(4)
        .max(GIANT_BLOB_MIN_BYTES);

    // Count occurrences of every path in `all_entries` so we only isolate a
    // giant file when its paths do not collide with another changed entry.
    let mut path_counts: HashMap<&str, usize> = HashMap::new();
    for e in all_entries {
        if let Some(p) = &e.old_path {
            *path_counts.entry(p.as_str()).or_default() += 1;
        }
        if let Some(p) = &e.new_path
            && e.old_path.as_deref() != Some(p.as_str())
        {
            *path_counts.entry(p.as_str()).or_default() += 1;
        }
    }

    let mut isolated_indices = Vec::new();
    let mut bulk_indices = Vec::new();
    let mut excluded_paths: Vec<String> = Vec::new();

    for (idx, entry) in selected.iter().enumerate() {
        let old_sz = blob_sizes.get(&entry.old_oid).copied().unwrap_or(0);
        let new_sz = blob_sizes.get(&entry.new_oid).copied().unwrap_or(0);
        let is_giant = !entry.is_binary && old_sz.max(new_sz) > huge_threshold;

        let path_collision = entry
            .old_path
            .as_deref()
            .is_some_and(|p| path_counts.get(p).copied().unwrap_or(0) > 1)
            || entry
                .new_path
                .as_deref()
                .is_some_and(|p| path_counts.get(p).copied().unwrap_or(0) > 1);

        if is_giant && !path_collision {
            isolated_indices.push(idx);
            if let Some(p) = &entry.old_path {
                excluded_paths.push(p.clone());
            }
            if let Some(p) = &entry.new_path
                && entry.old_path.as_deref() != Some(p.as_str())
            {
                excluded_paths.push(p.clone());
            }
        } else {
            bulk_indices.push(idx);
        }
    }

    let mut results: Vec<Option<BoundedPatch>> = (0..selected.len()).map(|_| None).collect();

    for idx in isolated_indices {
        let patch = fetch_single_file_patch(repo_root, base_oid, head_oid, &selected[idx], limits)?;
        results[idx] = Some(patch);
    }

    if !bulk_indices.is_empty() {
        let bulk_patches = fetch_bulk_patches(
            repo_root,
            base_oid,
            head_oid,
            selected,
            &bulk_indices,
            &excluded_paths,
            limits,
        )?;
        for (idx, patch) in bulk_indices.into_iter().zip(bulk_patches) {
            results[idx] = Some(patch);
        }
    }

    results
        .into_iter()
        .enumerate()
        .map(|(idx, opt)| {
            opt.ok_or_else(|| ReviewError::Parse {
                context: "diff patch matching".to_owned(),
                message: format!("missing unified diff block for `{}`", selected[idx].display_path()),
            })
        })
        .collect()
}

fn fetch_single_file_patch(
    repo_root: &Path,
    base_oid: &CommitOid,
    head_oid: &CommitOid,
    entry: &DiffEntry,
    limits: &ReviewLimits,
) -> Result<BoundedPatch> {
    let context_flag = format!("-U{}", limits.context_lines);
    let rename = rename_flag(limits);

    let mut cmd = git_command(repo_root);
    cmd.args([
        "diff",
        &context_flag,
        &rename,
        "--no-ext-diff",
        "--no-textconv",
        base_oid.as_str(),
        head_oid.as_str(),
        "--",
    ]);
    if let Some(old) = &entry.old_path {
        cmd.arg(old);
    }
    if let Some(new) = &entry.new_path
        && entry.old_path.as_deref() != Some(new.as_str())
    {
        cmd.arg(new);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let mut reader = BufReader::new(stdout);
    let mut stderr = child.stderr.take().expect("piped stderr");

    let mut acc = PatchAccumulator::new(limits.max_patch_lines_per_file, limits.max_patch_bytes_per_file);
    let max_read = limits.max_patch_bytes_per_file.max(4096);
    while !acc.stopped {
        let Some(chunk) = read_line_capped(&mut reader, max_read)? else {
            break;
        };
        acc.push_chunk(chunk);
    }

    if acc.stopped {
        let _ = child.kill();
        let _ = child.wait();
    } else {
        let mut err_buf = String::new();
        let _ = stderr.read_to_string(&mut err_buf);
        let status = child.wait()?;
        if !status.success() {
            return Err(ReviewError::GitCommand {
                args: format!("diff {context_flag} {rename}"),
                message: err_buf.trim().to_owned(),
            });
        }
    }

    Ok(acc.finish())
}

fn fetch_bulk_patches(
    repo_root: &Path,
    base_oid: &CommitOid,
    head_oid: &CommitOid,
    selected: &[DiffEntry],
    bulk_indices: &[usize],
    excluded_paths: &[String],
    limits: &ReviewLimits,
) -> Result<Vec<BoundedPatch>> {
    let context_flag = format!("-U{}", limits.context_lines);
    let rename = rename_flag(limits);

    let mut cmd = git_command(repo_root);
    cmd.args([
        "diff",
        &context_flag,
        &rename,
        "--no-ext-diff",
        "--no-textconv",
        base_oid.as_str(),
        head_oid.as_str(),
        "--",
    ]);
    if !excluded_paths.is_empty() {
        cmd.arg(".");
        for path in excluded_paths {
            cmd.arg(format!(":(exclude,literal){path}"));
        }
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let mut reader = BufReader::new(stdout);
    let mut stderr = child.stderr.take().expect("piped stderr");

    let mut matched: Vec<Option<BoundedPatch>> = (0..bulk_indices.len()).map(|_| None).collect();
    let mut matched_count = 0usize;

    let max_read = limits.max_patch_bytes_per_file.max(4096);

    // State for the active file block being streamed.
    struct ActiveBlock {
        header_lines: Vec<LineChunk>,
        target_pos: Option<usize>,
        acc: PatchAccumulator,
    }

    let mut active: Option<ActiveBlock> = None;
    let mut killed_early = false;

    while let Some(chunk) = read_line_capped(&mut reader, max_read)? {
        if chunk.bytes.starts_with(b"diff --git ") {
            // Finalize previous block if it matched one of our bulk targets.
            if let Some(prev) = active.take()
                && let Some(pos) = finalize_block(prev, selected, bulk_indices, &mut matched)
            {
                let _ = pos;
                matched_count += 1;
                if matched_count == bulk_indices.len() {
                    killed_early = true;
                    break;
                }
            }

            let mut acc = PatchAccumulator::new(limits.max_patch_lines_per_file, limits.max_patch_bytes_per_file);
            // Try matching immediately on `diff --git` when unique; otherwise hold
            // extended headers until `rename from`/`---`/`+++`/`@@` disambiguate.
            let header_lines = vec![chunk];
            let target_pos = match_bulk_target(&header_lines, selected, bulk_indices, &matched);
            if target_pos.is_some() {
                for h in &header_lines {
                    acc.push_line_bytes(&h.bytes, h.over_cap);
                }
            }
            active = Some(ActiveBlock {
                header_lines,
                target_pos,
                acc,
            });
            continue;
        }

        if let Some(block) = &mut active {
            if block.target_pos.is_some() {
                if !block.acc.stopped {
                    block.acc.push_chunk(chunk);
                }
            } else {
                // Still disambiguating a rename/path header.
                let is_hunk = chunk.bytes.starts_with(b"@@ ");
                block.header_lines.push(chunk);
                if let Some(pos) = match_bulk_target(&block.header_lines, selected, bulk_indices, &matched) {
                    block.target_pos = Some(pos);
                    for h in &block.header_lines {
                        if !block.acc.stopped {
                            block.acc.push_line_bytes(&h.bytes, h.over_cap);
                        }
                    }
                    block.header_lines.clear();
                } else if is_hunk || block.header_lines.len() > 16 {
                    // Unselected file (e.g. past max_files); skip remaining lines.
                    block.header_lines.clear();
                }
            }
        }
    }

    if !killed_early && let Some(prev) = active.take() {
        let _ = finalize_block(prev, selected, bulk_indices, &mut matched);
    }

    if killed_early {
        let _ = child.kill();
        let _ = child.wait();
    } else {
        let mut err_buf = String::new();
        let _ = stderr.read_to_string(&mut err_buf);
        let status = child.wait()?;
        if !status.success() {
            return Err(ReviewError::GitCommand {
                args: format!("diff {context_flag} {rename}"),
                message: err_buf.trim().to_owned(),
            });
        }
    }

    return matched
        .into_iter()
        .enumerate()
        .map(|(pos, opt)| {
            opt.ok_or_else(|| ReviewError::Parse {
                context: "bulk diff stream".to_owned(),
                message: format!(
                    "missing diff output for `{}`",
                    selected[bulk_indices[pos]].display_path()
                ),
            })
        })
        .collect();

    fn finalize_block(
        mut block: ActiveBlock,
        selected: &[DiffEntry],
        bulk_indices: &[usize],
        matched: &mut [Option<BoundedPatch>],
    ) -> Option<usize> {
        if block.target_pos.is_none()
            && !block.header_lines.is_empty()
            && let Some(pos) = match_bulk_target(&block.header_lines, selected, bulk_indices, matched)
        {
            block.target_pos = Some(pos);
            for h in &block.header_lines {
                if !block.acc.stopped {
                    block.acc.push_line_bytes(&h.bytes, h.over_cap);
                }
            }
        }
        let pos = block.target_pos?;
        if matched[pos].is_none() {
            matched[pos] = Some(block.acc.finish());
            Some(pos)
        } else {
            None
        }
    }
}

fn match_bulk_target(
    header_lines: &[LineChunk],
    selected: &[DiffEntry],
    bulk_indices: &[usize],
    already_matched: &[Option<BoundedPatch>],
) -> Option<usize> {
    let mut rename_from: Option<String> = None;
    let mut rename_to: Option<String> = None;
    let mut minus_path: Option<Option<String>> = None;
    let mut plus_path: Option<Option<String>> = None;
    let mut is_new_file = false;
    let mut is_deleted_file = false;

    for chunk in header_lines {
        let line = String::from_utf8_lossy(&chunk.bytes);
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(p) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("copy from "))
        {
            rename_from = Some(decode_maybe_quoted(p));
        } else if let Some(p) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            rename_to = Some(decode_maybe_quoted(p));
        } else if line.starts_with("new file mode ") {
            is_new_file = true;
        } else if line.starts_with("deleted file mode ") {
            is_deleted_file = true;
        } else if let Some(p) = line.strip_prefix("--- ") {
            minus_path = Some(parse_unified_header_path(p, "a/"));
        } else if let Some(p) = line.strip_prefix("+++ ") {
            plus_path = Some(parse_unified_header_path(p, "b/"));
        }
    }

    // 1. Exact match from rename/copy headers.
    if let (Some(old), Some(new)) = (&rename_from, &rename_to) {
        return bulk_indices.iter().enumerate().find_map(|(pos, &sel_idx)| {
            if already_matched[pos].is_some() {
                return None;
            }
            (selected[sel_idx].path_pair() == (Some(old.as_str()), Some(new.as_str()))).then_some(pos)
        });
    }

    // 2. Exact match from `---` + `+++` headers.
    if let (Some(old), Some(new)) = (&minus_path, &plus_path) {
        return bulk_indices.iter().enumerate().find_map(|(pos, &sel_idx)| {
            if already_matched[pos].is_some() {
                return None;
            }
            (selected[sel_idx].path_pair() == (old.as_deref(), new.as_deref())).then_some(pos)
        });
    }

    // 3. Match `diff --git` line (only return when unambiguous across unmatched targets).
    let first = String::from_utf8_lossy(&header_lines[0].bytes);
    let first = first.trim_end_matches(['\r', '\n']);
    if let Some(rest) = first.strip_prefix("diff --git ") {
        let mut candidates = bulk_indices.iter().enumerate().filter(|(pos, sel_idx)| {
            if already_matched[*pos].is_some() {
                return false;
            }
            let entry = &selected[**sel_idx];
            if is_new_file && entry.kind != FileChangeKind::Added {
                return false;
            }
            if is_deleted_file && entry.kind != FileChangeKind::Deleted {
                return false;
            }
            diff_git_matches_entry(rest, entry)
        });
        let first_hit = candidates.next().map(|(pos, _)| pos);
        if first_hit.is_some() && candidates.next().is_none() {
            return first_hit;
        }
    }

    None
}

fn diff_git_matches_entry(rest: &str, entry: &DiffEntry) -> bool {
    let old = entry.old_path.as_deref().or(entry.new_path.as_deref());
    let new = entry.new_path.as_deref().or(entry.old_path.as_deref());
    let (Some(old), Some(new)) = (old, new) else {
        return false;
    };

    let unquoted = format!("a/{old} b/{new}");
    if rest == unquoted {
        return true;
    }

    // Fallback when either path was C-quoted by Git (e.g. quotes, tabs, backslashes).
    if let Some((parsed_old, parsed_new)) = split_git_diff_paths(rest) {
        return parsed_old == old && parsed_new == new;
    }
    false
}

fn split_git_diff_paths(rest: &str) -> Option<(String, String)> {
    if rest.starts_with('"') {
        let end = find_quoted_end(rest)?;
        let old = decode_maybe_quoted(&rest[..end]);
        let new = decode_maybe_quoted(rest[end..].trim_start());
        Some((
            old.strip_prefix("a/").unwrap_or(&old).to_owned(),
            new.strip_prefix("b/").unwrap_or(&new).to_owned(),
        ))
    } else if rest.ends_with('"') {
        let split = rest
            .match_indices(" \"")
            .map(|(ix, _)| ix + 1)
            .find(|&ix| find_quoted_end(&rest[ix..]) == Some(rest.len() - ix))?;
        let old = &rest[..split - 1];
        let new = decode_maybe_quoted(&rest[split..]);
        Some((
            old.strip_prefix("a/").unwrap_or(old).to_owned(),
            new.strip_prefix("b/").unwrap_or(&new).to_owned(),
        ))
    } else {
        // Non-rename unquoted: both sides name the same path.
        for (ix, _) in rest.match_indices(" b/") {
            let old_side = &rest[..ix];
            let new_side = &rest[ix + 1..];
            if let (Some(a), Some(b)) = (old_side.strip_prefix("a/"), new_side.strip_prefix("b/"))
                && a == b
            {
                return Some((a.to_owned(), b.to_owned()));
            }
        }
        None
    }
}

fn find_quoted_end(s: &str) -> Option<usize> {
    let mut escaped = false;
    for (ix, ch) in s.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(ix + 1);
        }
    }
    None
}

fn parse_unified_header_path(raw: &str, prefix: &str) -> Option<String> {
    let raw = raw.split('\t').next().unwrap_or(raw);
    if raw == "/dev/null" {
        return None;
    }
    let decoded = decode_maybe_quoted(raw);
    Some(decoded.strip_prefix(prefix).unwrap_or(&decoded).to_owned())
}

fn decode_maybe_quoted(s: &str) -> String {
    if !(s.starts_with('"') && s.ends_with('"') && s.len() >= 2) {
        return s.to_owned();
    }
    let inner = &s[1..s.len() - 1];
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b't' => out.push(b'\t'),
            b'n' => out.push(b'\n'),
            b'v' => out.push(0x0b),
            b'f' => out.push(0x0c),
            b'r' => out.push(b'\r'),
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'0'..=b'7' => {
                let mut val = 0u8;
                let mut digits = 0;
                while digits < 3 && i < bytes.len() && matches!(bytes[i], b'0'..=b'7') {
                    val = val.wrapping_mul(8).wrapping_add(bytes[i] - b'0');
                    i += 1;
                    digits += 1;
                }
                out.push(val);
                continue;
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct LineChunk {
    bytes: Vec<u8>,
    over_cap: bool,
}

/// Reads one `\n`-terminated line from `reader`, retaining at most `max_keep` bytes
/// in memory while draining the rest of an oversized line safely.
fn read_line_capped<R: BufRead>(reader: &mut R, max_keep: usize) -> Result<Option<LineChunk>> {
    let mut kept = Vec::new();
    let mut over_cap = false;

    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            if kept.is_empty() && !over_cap {
                return Ok(None);
            }
            return Ok(Some(LineChunk { bytes: kept, over_cap }));
        }

        if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            let take = nl + 1;
            if kept.len() + take <= max_keep {
                kept.extend_from_slice(&buf[..take]);
            } else {
                over_cap = true;
            }
            reader.consume(take);
            return Ok(Some(LineChunk { bytes: kept, over_cap }));
        } else {
            let len = buf.len();
            if kept.len() + len <= max_keep {
                kept.extend_from_slice(buf);
            } else {
                over_cap = true;
            }
            reader.consume(len);
        }
    }
}

struct PatchAccumulator {
    max_lines: usize,
    max_bytes: usize,
    text: String,
    lines: usize,
    truncated: bool,
    reason: Option<PatchTruncationReason>,
    stopped: bool,
}

impl PatchAccumulator {
    fn new(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            max_lines,
            max_bytes,
            text: String::new(),
            lines: 0,
            truncated: false,
            reason: None,
            stopped: false,
        }
    }

    fn push_chunk(&mut self, chunk: LineChunk) {
        self.push_line_bytes(&chunk.bytes, chunk.over_cap);
    }

    fn push_line_bytes(&mut self, bytes: &[u8], over_cap: bool) {
        if self.stopped {
            return;
        }
        if self.lines >= self.max_lines {
            self.truncated = true;
            self.reason = Some(PatchTruncationReason::MaxLinesPerFile);
            self.stopped = true;
            return;
        }
        if over_cap {
            self.truncated = true;
            self.reason = Some(PatchTruncationReason::MaxBytesPerFile);
            self.stopped = true;
            return;
        }
        let line = String::from_utf8_lossy(bytes);
        if self.text.len() + line.len() > self.max_bytes {
            self.truncated = true;
            self.reason = Some(PatchTruncationReason::MaxBytesPerFile);
            self.stopped = true;
            return;
        }
        self.text.push_str(&line);
        self.lines += 1;
    }

    fn finish(mut self) -> BoundedPatch {
        if self.truncated {
            strip_dangling_minus_header(&mut self.text, &mut self.lines);
        }
        BoundedPatch {
            text: self.text,
            lines: self.lines,
            truncated: self.truncated,
            reason: self.reason,
        }
    }
}

fn apply_total_byte_budget(mut patch: BoundedPatch, remaining_total: usize, limits: &ReviewLimits) -> BoundedPatch {
    if patch.text.len() <= remaining_total {
        return patch;
    }

    let mut cut_bytes = 0usize;
    let mut kept_lines = 0usize;
    for row in patch.text.split_inclusive('\n') {
        if cut_bytes + row.len() > remaining_total {
            break;
        }
        cut_bytes += row.len();
        kept_lines += 1;
    }

    patch.text.truncate(cut_bytes);
    strip_dangling_minus_header(&mut patch.text, &mut kept_lines);
    patch.lines = kept_lines;
    patch.truncated = true;
    if remaining_total < limits.max_patch_bytes_per_file {
        patch.reason = Some(PatchTruncationReason::MaxTotalPatchBytes);
    } else if patch.reason.is_none() {
        patch.reason = Some(PatchTruncationReason::MaxBytesPerFile);
    }
    patch
}

/// Never end a truncated patch on `--- ...` without its matching `+++ ...` line,
/// so downstream unified-diff parsers (e.g. `gpui-component`) do not reject it.
fn strip_dangling_minus_header(text: &mut String, lines: &mut usize) {
    let trimmed = text.trim_end_matches('\n');
    let last_line_start = trimmed.rfind('\n').map_or(0, |ix| ix + 1);
    if trimmed[last_line_start..].starts_with("--- ") {
        text.truncate(last_line_start);
        *lines = lines.saturating_sub(1);
    }
}
