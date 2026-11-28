use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use mc_review::{
    DiffReview, FileChangeKind, PatchTruncationReason, RefRole, ReviewError, ReviewLimits, ReviewRequest, inspect_diff,
    review_commits,
};
use tempfile::TempDir;

struct TestRepo {
    dir: TempDir,
}

impl TestRepo {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let repo = Self { dir };
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "Test Author"]);
        repo.git(&["config", "user.email", "test@example.com"]);
        repo
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(self.dir.path())
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn write_file(&self, rel: &str, bytes: &[u8]) {
        let full = self.dir.path().join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(full, bytes).expect("write file");
    }

    fn commit_all(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", msg]);
        self.git(&["rev-parse", "HEAD"])
    }
}

#[test]
fn inspects_immutable_commits_and_typed_revision_metadata() {
    let repo = TestRepo::new();
    repo.write_file("src/lib.rs", b"pub fn one() -> u32 {\n    1\n}\n");
    let base_sha = repo.commit_all("initial commit");
    repo.git(&["tag", "-a", "v0.1.0", "-m", "release v0.1.0"]);

    repo.git(&["checkout", "-b", "feature/review"]);
    repo.write_file(
        "src/lib.rs",
        b"pub fn one() -> u32 {\n    10\n}\n\npub fn two() -> u32 {\n    2\n}\n",
    );
    repo.write_file("README.md", b"# Minimal Code\n");
    let head_sha = repo.commit_all("add two and update one");

    // Inspect via annotated tag + branch name.
    let review =
        inspect_diff(repo.path(), "v0.1.0", "feature/review", ReviewLimits::default()).expect("review succeeds");

    assert_eq!(review.revisions.base.oid.as_str(), base_sha);
    assert_eq!(review.revisions.base.requested_ref, "v0.1.0");
    assert_eq!(review.revisions.base.summary, "initial commit");
    assert_eq!(review.revisions.base.author_name, "Test Author");
    assert_eq!(review.revisions.base.author_email, "test@example.com");
    assert!(review.revisions.base.parent_oids.is_empty());
    assert!(!review.revisions.base.authored_at.is_empty());
    assert!(!review.revisions.base.committed_at.is_empty());

    assert_eq!(review.revisions.head.oid.as_str(), head_sha);
    assert_eq!(review.revisions.head.requested_ref, "feature/review");
    assert_eq!(review.revisions.head.summary, "add two and update one");
    assert_eq!(review.revisions.head.parent_oids.len(), 1);
    assert_eq!(review.revisions.head.parent_oids[0].as_str(), base_sha);
    assert_eq!(
        review.revisions.merge_base.as_ref().map(|o| o.as_str()),
        Some(base_sha.as_str())
    );
    assert!(!review.revisions.same_commit);
    assert!(!review.revisions.same_tree);

    assert_eq!(review.summary.total_files, 2);
    assert_eq!(review.summary.returned_files, 2);
    assert!(!review.summary.files_truncated);
    assert!(!review.summary.any_truncated);
    assert_eq!(review.summary.total_added_lines, 6);
    assert_eq!(review.summary.total_removed_lines, 1);

    let readme = review.files.iter().find(|f| f.path == "README.md").unwrap();
    assert_eq!(readme.kind, FileChangeKind::Added);
    assert_eq!(readme.old_path, None);
    assert_eq!(readme.new_path.as_deref(), Some("README.md"));
    assert_eq!(readme.added_lines, 1);
    assert_eq!(readme.removed_lines, 0);
    assert!(readme.patch.contains("+++ b/README.md"));

    // Typed JSON serialization roundtrip for frontend/IPC wiring.
    let json = serde_json::to_string(&review).expect("serialize");
    let decoded: DiffReview = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, review);

    // Same commit returns empty file list cleanly.
    let same =
        inspect_diff(repo.path(), &head_sha, &head_sha[..8], ReviewLimits::default()).expect("same commit review");
    assert!(same.revisions.same_commit);
    assert!(same.revisions.same_tree);
    assert!(same.files.is_empty());
    assert_eq!(same.summary.total_files, 0);
}

#[test]
fn handles_paths_with_spaces_leading_dash_and_renames() {
    let repo = TestRepo::new();
    repo.write_file("dir with spaces/file one.txt", b"alpha\nbeta\ngamma\ndelta\n");
    repo.write_file("dir with spaces/pure old.txt", b"stay same\nline 2\nline 3\n");
    repo.write_file("-dash name.txt", b"before\n");
    repo.write_file("edited old name.txt", b"line 1\nline 2\nline 3\nline 4\nline 5\n");
    let base = repo.commit_all("base with spaces");

    repo.write_file("dir with spaces/file one.txt", b"alpha\nbeta changed\ngamma\ndelta\n");
    repo.git(&["mv", "dir with spaces/pure old.txt", "dir with spaces/pure new.txt"]);
    repo.write_file("-dash name.txt", b"before\nafter\n");

    repo.git(&["mv", "edited old name.txt", "edited new name.txt"]);
    repo.write_file(
        "edited new name.txt",
        b"line 1\nline 2\nline 3\nline 4 edited\nline 5\n",
    );

    let head = repo.commit_all("spaces and renames");

    let review = inspect_diff(repo.path(), &base, &head, ReviewLimits::default()).unwrap();

    let spaced = review
        .files
        .iter()
        .find(|f| f.path == "dir with spaces/file one.txt")
        .expect("spaced modified file");
    assert_eq!(spaced.kind, FileChangeKind::Modified);
    assert_eq!(spaced.added_lines, 1);
    assert_eq!(spaced.removed_lines, 1);
    assert!(
        spaced
            .patch
            .starts_with("diff --git a/dir with spaces/file one.txt b/dir with spaces/file one.txt")
    );

    let pure_rename = review
        .files
        .iter()
        .find(|f| f.path == "dir with spaces/pure new.txt")
        .expect("pure rename");
    assert_eq!(pure_rename.kind, FileChangeKind::Renamed);
    assert_eq!(pure_rename.old_path.as_deref(), Some("dir with spaces/pure old.txt"));
    assert_eq!(pure_rename.new_path.as_deref(), Some("dir with spaces/pure new.txt"));
    assert_eq!(pure_rename.similarity, Some(100));
    assert_eq!(pure_rename.added_lines, 0);
    assert_eq!(pure_rename.removed_lines, 0);
    assert!(pure_rename.patch.contains("rename from dir with spaces/pure old.txt"));
    assert!(pure_rename.patch.contains("rename to dir with spaces/pure new.txt"));

    let dash = review
        .files
        .iter()
        .find(|f| f.path == "-dash name.txt")
        .expect("dash-prefixed path");
    assert_eq!(dash.kind, FileChangeKind::Modified);
    assert_eq!(dash.added_lines, 1);
    assert_eq!(dash.removed_lines, 0);

    let edited_rename = review
        .files
        .iter()
        .find(|f| f.path == "edited new name.txt")
        .expect("edited rename");
    assert_eq!(edited_rename.kind, FileChangeKind::Renamed);
    assert_eq!(edited_rename.old_path.as_deref(), Some("edited old name.txt"));
    assert_eq!(edited_rename.new_path.as_deref(), Some("edited new name.txt"));
    assert!(edited_rename.similarity.is_some());
    assert_eq!(edited_rename.added_lines, 1);
    assert_eq!(edited_rename.removed_lines, 1);
    assert!(edited_rename.patch.contains("rename from edited old name.txt"));
    assert!(edited_rename.patch.contains("rename to edited new name.txt"));
    assert!(edited_rename.patch.contains("@@ "));

    // Disabling rename detection reports Deleted + Added instead of Renamed.
    let no_renames = inspect_diff(
        repo.path(),
        &base,
        &head,
        ReviewLimits {
            detect_renames: false,
            ..ReviewLimits::default()
        },
    )
    .unwrap();
    let old_pure = no_renames
        .files
        .iter()
        .find(|f| f.path == "dir with spaces/pure old.txt")
        .expect("deleted when rename detection off");
    assert_eq!(old_pure.kind, FileChangeKind::Deleted);
    assert_eq!(old_pure.new_path, None);
}

#[test]
fn handles_binary_files_added_modified_and_deleted() {
    let repo = TestRepo::new();
    repo.write_file("assets/mod.bin", b"\x00\x01\x02\x03\xff");
    repo.write_file(
        "assets/gone.bin",
        b"GONE-BINARY\x00\x11\x22\x33\x44\x55\x66\x77\x88\x99",
    );
    let base = repo.commit_all("base binary");

    repo.write_file("assets/mod.bin", b"\x00\x01\x99\x03\xff\xee");
    repo.write_file(
        "assets/new image.png",
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xaa\xbb\xcc\xdd",
    );
    fs::remove_file(repo.path().join("assets/gone.bin")).unwrap();
    let head = repo.commit_all("update binaries");

    let review = inspect_diff(repo.path(), &base, &head, ReviewLimits::default()).unwrap();
    assert_eq!(review.summary.total_files, 3);
    assert_eq!(review.summary.binary_files, 3);
    assert_eq!(review.summary.total_added_lines, 0);
    assert_eq!(review.summary.total_removed_lines, 0);

    for file in &review.files {
        assert!(file.is_binary, "expected binary: {}", file.path);
        assert_eq!(file.added_lines, 0);
        assert_eq!(file.removed_lines, 0);
        assert!(
            file.patch.contains("Binary files "),
            "expected binary notice in patch for {}: {:?}",
            file.path,
            file.patch
        );
    }

    let added = review.files.iter().find(|f| f.path == "assets/new image.png").unwrap();
    assert_eq!(added.kind, FileChangeKind::Added);
    let deleted = review.files.iter().find(|f| f.path == "assets/gone.bin").unwrap();
    assert_eq!(deleted.kind, FileChangeKind::Deleted);
}

#[test]
fn rejects_invalid_refs_non_commits_and_invalid_repos() {
    let repo = TestRepo::new();
    repo.write_file("a.txt", b"hello\n");
    let sha = repo.commit_all("first");

    // Non-commit object (tree and blob) must be rejected.
    let tree_sha = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let err = inspect_diff(repo.path(), &tree_sha, "HEAD", ReviewLimits::default()).unwrap_err();
    assert!(matches!(
        err,
        ReviewError::InvalidRef {
            role: RefRole::Base,
            ..
        }
    ));

    let err = inspect_diff(repo.path(), &sha, "HEAD:a.txt", ReviewLimits::default()).unwrap_err();
    assert!(matches!(
        err,
        ReviewError::InvalidRef {
            role: RefRole::Head,
            ..
        }
    ));

    // Missing, empty, control-char, and flag-like refs.
    for bad in ["", "   ", "no-such-branch", "bad\0ref", "bad\nref", "--help", "-p"] {
        let err = inspect_diff(repo.path(), bad, "HEAD", ReviewLimits::default()).unwrap_err();
        assert!(
            matches!(
                err,
                ReviewError::InvalidRef {
                    role: RefRole::Base,
                    ..
                }
            ),
            "expected InvalidRef for {bad:?}, got {err:?}"
        );
    }

    // Invalid limits.
    let err = inspect_diff(
        repo.path(),
        "HEAD",
        "HEAD",
        ReviewLimits {
            rename_threshold: Some(101),
            ..ReviewLimits::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, ReviewError::InvalidLimits(_)));

    // Non-git directory and non-existent path.
    let plain_dir = TempDir::new().unwrap();
    let err = inspect_diff(plain_dir.path(), "HEAD", "HEAD", ReviewLimits::default()).unwrap_err();
    assert!(matches!(err, ReviewError::InvalidRepo { .. }));

    let missing = plain_dir.path().join("does-not-exist");
    let err = inspect_diff(&missing, "HEAD", "HEAD", ReviewLimits::default()).unwrap_err();
    assert!(matches!(err, ReviewError::InvalidRepo { .. }));
}

#[test]
fn enforces_content_limits_preserving_full_counts_and_utf8_boundaries() {
    let repo = TestRepo::new();
    repo.write_file("a_small.txt", b"line 1\nline 2\n");
    repo.write_file("b_many_lines.txt", b"seed\n");
    repo.write_file("c_utf8_long.txt", b"seed\n");
    repo.write_file("d_extra.txt", b"seed\n");
    let base = repo.commit_all("base");

    repo.write_file("a_small.txt", b"line 1\nline 2 edited\n");
    let many: String = (0..120).map(|i| format!("row-{i:03}\n")).collect();
    repo.write_file("b_many_lines.txt", many.as_bytes());
    let utf8_row = format!("é{}\n", "🦀".repeat(80));
    repo.write_file("c_utf8_long.txt", utf8_row.as_bytes());
    repo.write_file("d_extra.txt", b"seed\nextra\n");
    let head = repo.commit_all("changes");

    // 1. Per-file line limit + exact boundary check.
    let small_only = inspect_diff(
        repo.path(),
        &base,
        &head,
        ReviewLimits {
            max_files: 1,
            ..ReviewLimits::default()
        },
    )
    .unwrap();
    assert_eq!(small_only.summary.total_files, 4);
    assert_eq!(small_only.summary.returned_files, 1);
    assert!(small_only.summary.files_truncated);
    assert!(small_only.summary.any_truncated);
    assert_eq!(small_only.files[0].path, "a_small.txt");
    assert!(!small_only.files[0].truncated);

    // Exact line boundary on a_small.txt succeeds untruncated.
    let exact_lines = small_only.files[0].patch_lines;
    let at_exact = inspect_diff(
        repo.path(),
        &base,
        &head,
        ReviewLimits {
            max_files: 1,
            max_patch_lines_per_file: exact_lines,
            max_patch_bytes_per_file: small_only.files[0].patch_bytes,
            ..ReviewLimits::default()
        },
    )
    .unwrap();
    assert!(!at_exact.files[0].truncated);
    assert_eq!(at_exact.files[0].patch_lines, exact_lines);

    // 2. Per-file line and byte limits on b_many_lines.txt and c_utf8_long.txt.
    let limited = inspect_diff(
        repo.path(),
        &base,
        &head,
        ReviewLimits {
            max_files: 4,
            max_patch_lines_per_file: 12,
            max_patch_bytes_per_file: 240,
            max_total_patch_bytes: 100_000,
            ..ReviewLimits::default()
        },
    )
    .unwrap();

    let b = limited.files.iter().find(|f| f.path == "b_many_lines.txt").unwrap();
    assert!(b.truncated);
    assert_eq!(b.truncation_reason, Some(PatchTruncationReason::MaxLinesPerFile));
    assert!(b.patch_lines <= 12);
    assert!(b.patch_bytes <= 240);
    // Full numstat line counts remain exact even when patch is truncated.
    assert_eq!(b.added_lines, 120);
    assert_eq!(b.removed_lines, 1);

    let c = limited.files.iter().find(|f| f.path == "c_utf8_long.txt").unwrap();
    assert!(c.truncated);
    assert_eq!(c.truncation_reason, Some(PatchTruncationReason::MaxBytesPerFile));
    assert!(c.patch_bytes <= 240);
    assert!(!c.patch.ends_with("--- a/c_utf8_long.txt\n"));
    assert_eq!(c.added_lines, 1);

    // 3. Total patch byte budget across multiple files.
    let total_budget = 260;
    let total_capped = inspect_diff(
        repo.path(),
        &base,
        &head,
        ReviewLimits {
            max_files: 4,
            max_patch_lines_per_file: 400,
            max_patch_bytes_per_file: 48_000,
            max_total_patch_bytes: total_budget,
            ..ReviewLimits::default()
        },
    )
    .unwrap();
    assert!(total_capped.summary.total_patch_bytes <= total_budget);
    assert!(total_capped.summary.any_truncated);
    assert!(
        total_capped
            .files
            .iter()
            .any(|f| f.truncation_reason == Some(PatchTruncationReason::MaxTotalPatchBytes))
    );
}

#[test]
fn isolates_giant_text_file_without_starving_other_files() {
    let repo = TestRepo::new();
    repo.write_file("a_huge.txt", b"start\n");
    repo.write_file("b_tiny.txt", b"before\n");
    let base = repo.commit_all("base");

    // > 512 KiB blob so the giant-file isolation path runs.
    let huge = "0123456789abcdef0123456789abcdef\n".repeat(20_000);
    repo.write_file("a_huge.txt", huge.as_bytes());
    repo.write_file("b_tiny.txt", b"after\n");
    let head = repo.commit_all("giant + tiny");

    let review = inspect_diff(
        repo.path(),
        &base,
        &head,
        ReviewLimits {
            max_patch_lines_per_file: 20,
            max_patch_bytes_per_file: 1024,
            ..ReviewLimits::default()
        },
    )
    .unwrap();

    assert_eq!(review.files.len(), 2);
    let a = &review.files[0];
    assert_eq!(a.path, "a_huge.txt");
    assert!(a.truncated);
    assert!(a.patch_lines <= 20);
    assert!(a.patch_bytes <= 1024);
    assert_eq!(a.added_lines, 20_000);
    assert_eq!(a.removed_lines, 1);

    let b = &review.files[1];
    assert_eq!(b.path, "b_tiny.txt");
    assert!(!b.truncated);
    assert_eq!(b.added_lines, 1);
    assert_eq!(b.removed_lines, 1);
    assert!(b.patch.contains("+after"));
}

#[test]
fn does_not_mutate_refs_checkout_or_index_and_ignores_repo_diff_config() {
    let repo = TestRepo::new();
    repo.write_file("tracked.txt", b"one\n");
    let base = repo.commit_all("base");

    repo.write_file("tracked.txt", b"two\n");
    let head = repo.commit_all("head");

    // Configure adversarial repo-local diff settings that must be overridden/ignored.
    repo.git(&["config", "diff.mnemonicPrefix", "true"]);
    repo.git(&["config", "diff.noprefix", "true"]);
    repo.git(&["config", "diff.external", "false"]);

    // Create dirty staged + unstaged + untracked changes in working tree and move to another branch.
    repo.git(&["checkout", "-b", "scratch"]);
    repo.write_file("tracked.txt", b"dirty working tree\n");
    repo.write_file("staged.txt", b"staged only\n");
    repo.git(&["add", "staged.txt"]);
    repo.write_file("untracked.txt", b"untracked\n");

    let status_before = repo.git(&["status", "--porcelain"]);
    let head_before = repo.git(&["rev-parse", "HEAD"]);
    let main_before = repo.git(&["rev-parse", "main"]);

    // Invoke from a subdirectory to also verify repo_root normalization.
    let sub = repo.path().join("nested");
    fs::create_dir_all(&sub).unwrap();
    let req = ReviewRequest::new(&sub, &base, "main");
    let review = review_commits(&req).unwrap();

    assert_eq!(review.revisions.base.oid.as_str(), base);
    assert_eq!(review.revisions.head.oid.as_str(), head);
    assert_eq!(review.files.len(), 1);
    assert_eq!(review.files[0].path, "tracked.txt");
    assert!(review.files[0].patch.contains("--- a/tracked.txt"));
    assert!(review.files[0].patch.contains("+++ b/tracked.txt"));
    assert!(!review.files[0].patch.contains("dirty working tree"));

    assert_eq!(repo.git(&["status", "--porcelain"]), status_before);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(repo.git(&["rev-parse", "main"]), main_before);
    assert!(!repo.path().join(".git/index.lock").exists());

    // Canonicalize comparison avoids Windows short/verbatim path formatting differences.
    let canonical_repo = fs::canonicalize(repo.path()).unwrap();
    let canonical_root = fs::canonicalize(PathBuf::from(&review.repo_root)).unwrap();
    assert_eq!(canonical_root, canonical_repo);
}
