//! Capture, projection, rollback and diff bounds. No filesystem.

use mc_changes::{
    CaptureError, CaptureRequest, ChangeKind, ChangeLimits, ChangeLog, FileSnapshot, PatchTruncationReason, capture,
};
use mc_core::{Tag, VersionId};
use xxhash_rust::xxh3::xxh3_64;

fn snap(bytes: &[u8]) -> FileSnapshot {
    FileSnapshot::from_bytes(bytes.to_vec(), Some(Tag(0x00A1)), Some(VersionId(7)))
}

fn take(
    kind: ChangeKind,
    old: Option<&str>,
    new: Option<&str>,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> mc_changes::UncommittedChange {
    let mut request = CaptureRequest::new("call-1", "edit", kind).paths(old.map(str::to_owned), new.map(str::to_owned));
    request.before = before.map(snap);
    request.after = after.map(snap);
    capture(request).unwrap()
}

#[test]
fn create_delete_rename_and_edit_keep_exact_bytes() {
    let created = take(
        ChangeKind::Added,
        None,
        Some("src/new.rs"),
        None,
        Some(b"fn main() {}\n"),
    );
    assert_eq!(created.old_path, None);
    assert_eq!(created.new_path.as_deref(), Some("src/new.rs"));
    assert!(created.before.is_none());
    let after = created.after.unwrap();
    assert_eq!(after.bytes, b"fn main() {}\n");
    assert_eq!(after.size, after.bytes.len() as u64);
    assert_eq!(after.hash64, xxh3_64(&after.bytes));
    assert_eq!(after.tag, Some(Tag(0x00A1)));
    assert_eq!(after.version, Some(VersionId(7)));
    assert!(created.patch.starts_with("--- /dev/null\n+++ b/src/new.rs\n"));
    assert!(created.patch.contains("+fn main() {}"));
    assert_eq!(created.added_lines, 1);
    assert!(!created.truncated);

    let deleted = take(ChangeKind::Deleted, Some(r"dir\old.txt"), None, Some(b"gone\r\n"), None);
    assert_eq!(deleted.old_path.as_deref(), Some("dir/old.txt"));
    assert!(deleted.new_path.is_none() && deleted.after.is_none());
    assert_eq!(deleted.before.unwrap().bytes, b"gone\r\n");
    assert!(deleted.patch.starts_with("--- a/dir/old.txt\n+++ /dev/null\n"));
    assert_eq!(deleted.removed_lines, 1);

    let before = b"\xEF\xBB\xBFkeep\r\nme\n";
    let after_bytes = b"\xEF\xBB\xBFkeep\r\nchanged\n";
    let edited = take(
        ChangeKind::Modified,
        Some("a.txt"),
        Some("a.txt"),
        Some(before),
        Some(after_bytes),
    );
    assert_eq!(edited.old_path, edited.new_path);
    assert_eq!(edited.before.unwrap().bytes, before);
    assert_eq!(edited.after.unwrap().bytes, after_bytes);
    assert!(edited.patch.contains("-me\n") || edited.patch.contains("-\u{FEFF}keep\r") || edited.patch.contains("-me"));
    assert!(edited.added_lines >= 1 && edited.removed_lines >= 1);

    let renamed = take(
        ChangeKind::Renamed,
        Some("a.txt"),
        Some("sub/b.txt"),
        Some(b"same\n"),
        Some(b"same\n"),
    );
    assert_eq!(
        (renamed.old_path.as_deref(), renamed.new_path.as_deref()),
        (Some("a.txt"), Some("sub/b.txt"))
    );
    assert_eq!(renamed.before.unwrap().bytes, renamed.after.unwrap().bytes);
    assert!(renamed.patch.starts_with("--- a/a.txt\n+++ b/sub/b.txt\n"));
    assert_eq!((renamed.added_lines, renamed.removed_lines), (0, 0));
}

#[test]
fn rejects_shapes_that_undo_cannot_restore() {
    let added = CaptureRequest::new("", "write", ChangeKind::Added);
    assert_eq!(capture(added).unwrap_err(), CaptureError::EmptyCallId);

    let escaped = CaptureRequest::new("c", "edit", ChangeKind::Deleted)
        .paths(Some("../secret".into()), None)
        .snapshots(Some(snap(b"x")), None);
    assert!(matches!(capture(escaped), Err(CaptureError::Path(_))));

    let absolute = CaptureRequest::new("c", "write", ChangeKind::Added)
        .paths(None, Some("/tmp/x".into()))
        .snapshots(None, Some(snap(b"x")));
    assert!(matches!(capture(absolute), Err(CaptureError::Path(_))));

    let mismatched = CaptureRequest::new("c", "edit", ChangeKind::Modified)
        .paths(Some("a.txt".into()), Some("b.txt".into()))
        .snapshots(Some(snap(b"a")), Some(snap(b"b")));
    assert!(matches!(capture(mismatched), Err(CaptureError::Shape(_))));

    let mut bad = snap(b"abc");
    bad.hash64 ^= 1;
    let hashed = CaptureRequest::new("c", "edit", ChangeKind::Deleted)
        .paths(Some("a.txt".into()), None)
        .snapshots(Some(bad), None);
    assert!(matches!(capture(hashed), Err(CaptureError::Snapshot(_))));
}

#[test]
fn rollback_drops_projection_records_only() {
    let mut log = ChangeLog::new();
    let mut first = take(ChangeKind::Added, None, Some("one.txt"), None, Some(b"1\n"));
    first.call_id = "a".into();
    let mut second = take(
        ChangeKind::Modified,
        Some("two.txt"),
        Some("two.txt"),
        Some(b"old\n"),
        Some(b"new\n"),
    );
    second.call_id = "b".into();
    second.tool = "write".into();
    let mut third = take(ChangeKind::Deleted, Some("three.txt"), None, Some(b"z\n"), None);
    third.call_id = "b".into();
    log.record(first);
    log.record(second);
    log.record(third);

    let removed = log.rollback_path("b", "two.txt").unwrap();
    assert_eq!(removed.kind, ChangeKind::Modified);
    assert_eq!(removed.before.unwrap().bytes, b"old\n");
    let left: Vec<_> = log
        .project()
        .into_iter()
        .map(|change| change.new_path.or(change.old_path))
        .collect();
    assert_eq!(left, [Some("one.txt".into()), Some("three.txt".into())]);

    let rolled = log.rollback_call("b");
    assert_eq!(rolled.len(), 1);
    assert_eq!(rolled[0].kind, ChangeKind::Deleted);
    assert!(log.rollback_call("missing").is_empty());
    assert_eq!(log.project().len(), 1);
    assert_eq!(log.project()[0].call_id, "a");
}

#[test]
fn truncation_keeps_full_counts_and_exact_snapshots() {
    let after: String = (0..80).map(|n| format!("row {n} line\n")).collect();
    let limits = ChangeLimits {
        max_patch_lines: 6,
        max_patch_bytes: 48_000,
        context_lines: 1,
    };
    let change = CaptureRequest::new("call", "write", ChangeKind::Added)
        .paths(None, Some("wide.txt".into()))
        .snapshots(None, Some(snap(after.as_bytes())))
        .limits(limits)
        .pipe(capture)
        .unwrap();
    assert!(change.truncated);
    assert_eq!(change.truncation_reason, Some(PatchTruncationReason::MaxLinesPerFile));
    assert!(change.patch_lines <= 6);
    assert_eq!(change.patch_bytes, change.patch.len());
    assert_eq!(change.added_lines, 80);
    assert_eq!(change.after.unwrap().bytes, after.as_bytes());
    assert!(change.patch.ends_with('\n') || change.patch.is_empty());
    assert!(!change.patch.lines().last().is_some_and(|line| line.starts_with("--- ")));

    let exact = CaptureRequest::new("call", "edit", ChangeKind::Modified)
        .paths(Some("a.txt".into()), Some("a.txt".into()))
        .snapshots(Some(snap(b"old\n")), Some(snap(b"new\n")))
        .pipe(capture)
        .unwrap();
    let fit = ChangeLimits {
        max_patch_lines: exact.patch_lines,
        max_patch_bytes: exact.patch_bytes,
        context_lines: 3,
    };
    let bounded = CaptureRequest::new("call", "edit", ChangeKind::Modified)
        .paths(Some("a.txt".into()), Some("a.txt".into()))
        .snapshots(Some(snap(b"old\n")), Some(snap(b"new\n")))
        .limits(fit.clone())
        .pipe(capture)
        .unwrap();
    assert!(!bounded.truncated);
    assert_eq!(bounded.patch, exact.patch);

    let mut tight = fit;
    tight.max_patch_bytes = exact.patch_bytes.saturating_sub(1).max(1);
    let cut = CaptureRequest::new("call", "edit", ChangeKind::Modified)
        .paths(Some("a.txt".into()), Some("a.txt".into()))
        .snapshots(Some(snap(b"old\n")), Some(snap(b"new\n")))
        .limits(tight)
        .pipe(capture)
        .unwrap();
    assert!(cut.truncated);
    assert_eq!(cut.truncation_reason, Some(PatchTruncationReason::MaxBytesPerFile));
    assert!(cut.patch.len() <= exact.patch_bytes.saturating_sub(1).max(1));
    assert_eq!(cut.before.unwrap().bytes, b"old\n");
    assert_eq!(cut.after.unwrap().bytes, b"new\n");
    assert_eq!((cut.added_lines, cut.removed_lines), (1, 1));

    let huge = format!("{}\n", "é".repeat(80));
    let wide = CaptureRequest::new("call", "write", ChangeKind::Added)
        .paths(None, Some("my file.txt".into()))
        .snapshots(None, Some(snap(huge.as_bytes())))
        .limits(ChangeLimits {
            max_patch_lines: 20,
            max_patch_bytes: 24,
            context_lines: 0,
        })
        .pipe(capture)
        .unwrap();
    assert!(wide.truncated);
    assert!(wide.patch.len() <= 24);
    assert!(std::str::from_utf8(wide.patch.as_bytes()).is_ok());
    assert!(wide.patch.starts_with("--- ") || wide.patch.is_empty() || wide.patch.starts_with("+++ "));
    assert!(!wide.patch.contains('\u{FFFD}'));
    assert_eq!(wide.after.unwrap().bytes, huge.as_bytes());
    assert!(wide.patch.contains("\"b/my file.txt\"") || wide.patch.len() < "+++ \"b/my file.txt\"\n".len());

    let binary = CaptureRequest::new("call", "edit", ChangeKind::Modified)
        .paths(Some("blob.bin".into()), Some("blob.bin".into()))
        .snapshots(Some(snap(b"a\0b")), Some(snap(&[0xFF, 0xFE])))
        .pipe(capture)
        .unwrap();
    assert!(binary.patch.is_empty());
    assert_eq!(binary.truncation_reason, Some(PatchTruncationReason::NotUtf8));
    assert_eq!(binary.before.unwrap().bytes, b"a\0b");
    assert_eq!(binary.after.unwrap().bytes, [0xFF, 0xFE]);
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}

impl<T> Pipe for T {}
