//! Integration tests for conflict-aware workspace undo (`mc-undo`).

use std::fs;
use std::path::Path;

use mc_core::PathKey;
use mc_fs::WorkspaceFs;
use mc_store::{Origin, Store};
use mc_undo::{
    ChangeKind, ConflictReason, FileSnapshot, InvalidChangeReason, UndoChange, UndoError, UndoneAction, preflight,
    undo_call, undo_call_with_store, undo_changes, undo_changes_with_store,
};
use tempfile::TempDir;

fn setup() -> (TempDir, WorkspaceFs) {
    let dir = TempDir::new().expect("create tempdir");
    let fs = WorkspaceFs::new(dir.path()).expect("create WorkspaceFs");
    (dir, fs)
}

#[cfg(windows)]
fn try_symlink_file(target: &Path, link: &Path) -> bool {
    match std::os::windows::fs::symlink_file(target, link) {
        Ok(()) => true,
        Err(err) if err.raw_os_error() == Some(1314) || err.kind() == std::io::ErrorKind::PermissionDenied => false,
        Err(err) => panic!("unexpected symlink_file error: {err}"),
    }
}

#[cfg(unix)]
fn try_symlink_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).expect("symlink_file");
    true
}

#[test]
fn undo_create_removes_file_and_detects_external_edits() {
    let (dir, fs) = setup();
    fs.write_file("nested/new.rs", b"pub fn x() {}\n").unwrap();
    fs.write_file("nested/keep.rs", b"pub fn keep() {}\n").unwrap();

    let change = UndoChange::added("call-1", "nested/new.rs", FileSnapshot::from_bytes(b"pub fn x() {}\n"));

    // External modification blocks undo without deleting the file.
    fs.write_file("nested/new.rs", b"pub fn x() { /* user edit */ }\n")
        .unwrap();
    let err = undo_changes(&fs, std::slice::from_ref(&change)).unwrap_err();
    match err {
        UndoError::Conflicts(conflicts) => {
            assert_eq!(conflicts.len(), 1);
            assert_eq!(conflicts[0].call_id, "call-1");
            assert_eq!(conflicts[0].path, "nested/new.rs");
            assert!(matches!(conflicts[0].reason, ConflictReason::ModifiedExternally { .. }));
        }
        other => panic!("expected Conflicts, got {other:?}"),
    }
    assert!(dir.path().join("nested/new.rs").exists());

    // Restoring expected content allows undo to remove it cleanly.
    fs.write_file("nested/new.rs", b"pub fn x() {}\n").unwrap();
    let report = undo_changes(&fs, std::slice::from_ref(&change)).unwrap();
    assert_eq!(report.undone.len(), 1);
    assert_eq!(report.undone[0].action, UndoneAction::Deleted);
    assert_eq!(report.removed_paths, vec![PathKey("nested/new.rs".into())]);
    assert!(!dir.path().join("nested/new.rs").exists());
    assert_eq!(
        fs::read(dir.path().join("nested/keep.rs")).unwrap(),
        b"pub fn keep() {}\n"
    );

    // Second undo finds MissingOnDisk conflict.
    let err = undo_changes(&fs, &[change]).unwrap_err();
    assert!(matches!(
        err,
        UndoError::Conflicts(ref c) if c.len() == 1 && c[0].reason == ConflictReason::MissingOnDisk
    ));
}

#[test]
fn undo_modify_preserves_exact_bytes_bom_crlf_and_no_trailing_newline() {
    let (dir, fs) = setup();
    let before_bytes: Vec<u8> = [
        &[0xEF, 0xBB, 0xBF][..],
        b"first line\r\nsecond\nthird mixed  \r\nlast_no_nl",
    ]
    .concat();
    let after_bytes: Vec<u8> = b"replaced\n".to_vec();

    fs.write_file("mixed.txt", &after_bytes).unwrap();
    let change = UndoChange::modified(
        "call-2",
        "mixed.txt",
        FileSnapshot::from_bytes(before_bytes.clone()),
        FileSnapshot::from_bytes(after_bytes),
    );

    let report = undo_changes(&fs, &[change]).unwrap();
    assert_eq!(report.undone[0].action, UndoneAction::Restored);
    assert_eq!(report.restored_paths, vec![PathKey("mixed.txt".into())]);
    assert_eq!(fs::read(dir.path().join("mixed.txt")).unwrap(), before_bytes);
}

#[test]
fn undo_modify_preserves_zero_byte_before_snapshot() {
    let (dir, fs) = setup();
    fs.write_file("empty.txt", b"now has content\n").unwrap();
    let change = UndoChange::modified(
        "call-empty",
        "empty.txt",
        FileSnapshot::from_bytes(Vec::new()),
        FileSnapshot::from_bytes(b"now has content\n"),
    );

    undo_changes(&fs, &[change]).unwrap();
    assert_eq!(fs::read(dir.path().join("empty.txt")).unwrap(), b"");
}

#[test]
fn undo_delete_recreates_bytes_and_rejects_recreated_conflict() {
    let (dir, fs) = setup();
    let original = b"\xEF\xBB\xBFalpha\r\nbeta\r\n";
    let change = UndoChange::deleted("call-del", "gone/file.txt", FileSnapshot::from_bytes(original.to_vec()));

    // External actor recreated a file at the deleted path -> conflict, no overwrite.
    fs.write_file("gone/file.txt", b"external replacement\n").unwrap();
    let err = undo_changes(&fs, std::slice::from_ref(&change)).unwrap_err();
    assert!(matches!(
        err,
        UndoError::Conflicts(ref c) if c.len() == 1 && c[0].reason == ConflictReason::AlreadyExists
    ));
    assert_eq!(
        fs::read(dir.path().join("gone/file.txt")).unwrap(),
        b"external replacement\n"
    );

    // Remove the external file and even its parent dir; undo recreates parent dir + exact bytes.
    fs::remove_file(dir.path().join("gone/file.txt")).unwrap();
    fs::remove_dir(dir.path().join("gone")).unwrap();

    let report = undo_changes(&fs, &[change]).unwrap();
    assert_eq!(report.undone[0].action, UndoneAction::Recreated);
    assert_eq!(fs::read(dir.path().join("gone/file.txt")).unwrap(), original);
}

#[test]
fn undo_rename_handles_pure_rename_edited_rename_and_conflicts() {
    let (dir, fs) = setup();

    // Case 1: rename + content edit.
    let before = b"old body\r\n";
    let after = b"new body\r\n";
    fs.write_file("new_dir/after.rs", after).unwrap();

    let rename_edit = UndoChange::renamed(
        "call-mv-1",
        "old_dir/before.rs",
        "new_dir/after.rs",
        FileSnapshot::from_bytes(before.to_vec()),
        FileSnapshot::from_bytes(after.to_vec()),
    );

    // Conflict if old_path already exists externally.
    fs.write_file("old_dir/before.rs", b"intruder\n").unwrap();
    let err = undo_changes(&fs, std::slice::from_ref(&rename_edit)).unwrap_err();
    assert!(matches!(
        err,
        UndoError::Conflicts(ref c) if c.len() == 1 && c[0].path == "old_dir/before.rs" && c[0].reason == ConflictReason::AlreadyExists
    ));
    assert_eq!(fs::read(dir.path().join("new_dir/after.rs")).unwrap(), after);
    fs::remove_file(dir.path().join("old_dir/before.rs")).unwrap();

    // Conflict if new_path was modified externally.
    fs.write_file("new_dir/after.rs", b"external edit\n").unwrap();
    let err = undo_changes(&fs, std::slice::from_ref(&rename_edit)).unwrap_err();
    assert!(matches!(
        err,
        UndoError::Conflicts(ref c) if c.len() == 1 && c[0].path == "new_dir/after.rs" && matches!(c[0].reason, ConflictReason::ModifiedExternally { .. })
    ));
    assert!(!dir.path().join("old_dir/before.rs").exists());

    // Restore expected after-state and undo cleanly.
    fs.write_file("new_dir/after.rs", after).unwrap();
    let report = undo_changes(&fs, &[rename_edit]).unwrap();
    assert_eq!(report.undone[0].action, UndoneAction::RenamedBack);
    assert_eq!(fs::read(dir.path().join("old_dir/before.rs")).unwrap(), before);
    assert!(!dir.path().join("new_dir/after.rs").exists());

    // Case 2: chained renames a -> b -> c undone together.
    fs::remove_file(dir.path().join("old_dir/before.rs")).unwrap();
    fs.write_file("c.txt", b"v2\n").unwrap();
    let chain = vec![
        UndoChange::renamed(
            "c1",
            "a.txt",
            "b.txt",
            FileSnapshot::from_bytes(b"v1\n"),
            FileSnapshot::from_bytes(b"v1\n"),
        ),
        UndoChange::renamed(
            "c2",
            "b.txt",
            "c.txt",
            FileSnapshot::from_bytes(b"v1\n"),
            FileSnapshot::from_bytes(b"v2\n"),
        ),
    ];
    undo_changes(&fs, &chain).unwrap();
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"v1\n");
    assert!(!dir.path().join("b.txt").exists());
    assert!(!dir.path().join("c.txt").exists());
}

#[test]
fn preflight_reports_all_conflicts_before_mutating_any_file() {
    let (dir, fs) = setup();
    fs.write_file("clean.txt", b"created\n").unwrap();
    fs.write_file("dirty1.txt", b"external 1\n").unwrap();
    fs.write_file("dirty2.txt", b"external 2\n").unwrap();

    let changes = vec![
        UndoChange::added("c1", "clean.txt", FileSnapshot::from_bytes(b"created\n")),
        UndoChange::modified(
            "c2",
            "dirty1.txt",
            FileSnapshot::from_bytes(b"orig1\n"),
            FileSnapshot::from_bytes(b"edit1\n"),
        ),
        UndoChange::deleted("c3", "dirty2.txt", FileSnapshot::from_bytes(b"orig2\n")),
    ];

    let err = undo_changes(&fs, &changes).unwrap_err();
    match err {
        UndoError::Conflicts(conflicts) => {
            assert_eq!(conflicts.len(), 2);
            let paths: Vec<&str> = conflicts.iter().map(|c| c.path.as_str()).collect();
            assert!(paths.contains(&"dirty1.txt"));
            assert!(paths.contains(&"dirty2.txt"));
        }
        other => panic!("expected Conflicts, got {other:?}"),
    }

    // Clean file must NOT have been deleted because preflight failed.
    assert_eq!(fs::read(dir.path().join("clean.txt")).unwrap(), b"created\n");
}

#[test]
fn selective_undo_and_multi_step_same_file_chain() {
    let (dir, fs) = setup();
    // Simulate 3 changes in a run:
    // c1: create a.txt ("v1")
    // c2: edit a.txt ("v1" -> "v2")
    // c3: edit keep.txt ("k0" -> "k1")
    fs.write_file("a.txt", b"v2\n").unwrap();
    fs.write_file("keep.txt", b"k1\n").unwrap();

    let c1 = UndoChange::added("c1", "a.txt", FileSnapshot::from_bytes(b"v1\n"));
    let c2 = UndoChange::modified(
        "c2",
        "a.txt",
        FileSnapshot::from_bytes(b"v1\n"),
        FileSnapshot::from_bytes(b"v2\n"),
    );
    let c3 = UndoChange::modified(
        "c3",
        "keep.txt",
        FileSnapshot::from_bytes(b"k0\n"),
        FileSnapshot::from_bytes(b"k1\n"),
    );

    // Undoing only c1 without c2 fails preflight because a.txt is at v2, not v1.
    let err = preflight(&fs, std::slice::from_ref(&c1)).unwrap_err();
    assert!(matches!(err, UndoError::Conflicts(ref c) if c.len() == 1));
    assert!(dir.path().join("a.txt").exists());

    // Undoing c1 + c2 together succeeds and leaves keep.txt untouched.
    let report = undo_changes(&fs, &[c1, c2]).unwrap();
    assert_eq!(report.undone.len(), 2);
    assert!(!dir.path().join("a.txt").exists());
    assert_eq!(fs::read(dir.path().join("keep.txt")).unwrap(), b"k1\n");

    // undo_call filters by call_id.
    let report = undo_call(&fs, "c3", &[c3]).unwrap();
    assert_eq!(report.undone.len(), 1);
    assert_eq!(fs::read(dir.path().join("keep.txt")).unwrap(), b"k0\n");
}

#[test]
fn rejects_paths_escaping_workspace_and_protected_paths() {
    let (dir, fs) = setup();
    let outside_dir = TempDir::new().unwrap();
    let outside_file = outside_dir.path().join("secret.txt");
    fs::write(&outside_file, b"secret\n").unwrap();

    let escape_rel = UndoChange::added("c1", "../secret.txt", FileSnapshot::from_bytes(b"secret\n"));
    let escape_abs = UndoChange::added(
        "c2",
        outside_file.to_string_lossy().into_owned(),
        FileSnapshot::from_bytes(b"secret\n"),
    );
    let protected_git = UndoChange::modified(
        "c3",
        ".git/config",
        FileSnapshot::from_bytes(b"old\n"),
        FileSnapshot::from_bytes(b"new\n"),
    );
    let bad_root = UndoChange::deleted("c4", ".", FileSnapshot::from_bytes(b"x"));

    for bad in [escape_rel, escape_abs, protected_git, bad_root] {
        let err = undo_changes(&fs, &[bad]).unwrap_err();
        assert!(matches!(err, UndoError::InvalidChanges(_)), "got {err:?}");
    }

    // Verify specific reason variants.
    let err = undo_changes(
        &fs,
        &[UndoChange::added(
            "c1",
            "../secret.txt",
            FileSnapshot::from_bytes(b"secret\n"),
        )],
    )
    .unwrap_err();
    assert!(matches!(
        err,
        UndoError::InvalidChanges(ref e) if matches!(e[0].reason, InvalidChangeReason::PathEscape { .. })
    ));

    let err = undo_changes(
        &fs,
        &[UndoChange::added(
            "c2",
            ".mc/journal.log",
            FileSnapshot::from_bytes(b"x"),
        )],
    )
    .unwrap_err();
    assert!(matches!(
        err,
        UndoError::InvalidChanges(ref e) if matches!(e[0].reason, InvalidChangeReason::Protected { .. })
    ));

    // Symlink safety: escaping symlink and in-workspace symlink must both be rejected without touching targets.
    let escape_link = dir.path().join("escape_link.txt");
    if try_symlink_file(&outside_file, &escape_link) {
        let err = undo_changes(
            &fs,
            &[UndoChange::added(
                "c5",
                "escape_link.txt",
                FileSnapshot::from_bytes(b"secret\n"),
            )],
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UndoError::InvalidChanges(ref e) if matches!(e[0].reason, InvalidChangeReason::PathEscape { .. })
        ));
        assert_eq!(fs::read(&outside_file).unwrap(), b"secret\n");
    }

    fs.write_file("real_target.txt", b"hello\n").unwrap();
    let local_link = dir.path().join("local_link.txt");
    if try_symlink_file(&dir.path().join("real_target.txt"), &local_link) {
        let err = undo_changes(
            &fs,
            &[UndoChange::modified(
                "c6",
                "local_link.txt",
                FileSnapshot::from_bytes(b"old\n"),
                FileSnapshot::from_bytes(b"hello\n"),
            )],
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UndoError::Conflicts(ref c) if c[0].reason == ConflictReason::NotRegularFile
        ));
        assert_eq!(fs::read(dir.path().join("real_target.txt")).unwrap(), b"hello\n");
    }
}

#[test]
fn rejects_malformed_changes_and_snapshot_hash_mismatches() {
    let (_dir, fs) = setup();

    let mut bad_hash = FileSnapshot::from_bytes(b"hello\n");
    bad_hash.hash64 ^= 1;
    let err = undo_changes(&fs, &[UndoChange::added("c1", "a.txt", bad_hash)]).unwrap_err();
    assert!(matches!(
        err,
        UndoError::InvalidChanges(ref e) if matches!(e[0].reason, InvalidChangeReason::SnapshotIntegrity { .. })
    ));

    let bad_kind = UndoChange {
        call_id: "c2".into(),
        kind: ChangeKind::Renamed,
        old_path: Some("same.txt".into()),
        new_path: Some("same.txt".into()),
        before: Some(FileSnapshot::from_bytes(b"a")),
        after: Some(FileSnapshot::from_bytes(b"a")),
    };
    let err = undo_changes(&fs, &[bad_kind]).unwrap_err();
    assert!(matches!(
        err,
        UndoError::InvalidChanges(ref e) if matches!(e[0].reason, InvalidChangeReason::MalformedChange { .. })
    ));
}

#[test]
fn undo_with_store_updates_versions_as_external_and_removes_undone_creations() {
    let (_dir, fs) = setup();
    let mut store = Store::default();

    fs.write_file("edited.txt", b"v2\n").unwrap();
    fs.write_file("created.txt", b"new\n").unwrap();
    store
        .record_bytes(PathKey("edited.txt".into()), b"v2\n", Origin::Read { turn: 1 })
        .unwrap();
    store
        .record_bytes(PathKey("created.txt".into()), b"new\n", Origin::Read { turn: 1 })
        .unwrap();

    let changes = vec![
        UndoChange::modified(
            "c1",
            "edited.txt",
            FileSnapshot::from_bytes(b"v1\n"),
            FileSnapshot::from_bytes(b"v2\n"),
        ),
        UndoChange::added("c2", "created.txt", FileSnapshot::from_bytes(b"new\n")),
    ];

    undo_changes_with_store(&fs, &mut store, &changes).unwrap();

    let edited_cur = store.current(&PathKey("edited.txt".into())).unwrap();
    assert_eq!(edited_cur.origin, Origin::External);
    assert_eq!(edited_cur.snap.text.as_ref(), "v1\n");
    assert!(store.current(&PathKey("created.txt".into())).is_none());

    // undo_call_with_store undoes a single call by call_id and updates the store.
    fs.write_file("single.txt", b"after\n").unwrap();
    store
        .record_bytes(PathKey("single.txt".into()), b"after\n", Origin::Read { turn: 2 })
        .unwrap();
    let single = UndoChange::modified(
        "call-single",
        "single.txt",
        FileSnapshot::from_bytes(b"before\n"),
        FileSnapshot::from_bytes(b"after\n"),
    );
    let report = undo_call_with_store(&fs, &mut store, "call-single", &[single]).unwrap();
    assert_eq!(report.undone.len(), 1);
    let single_cur = store.current(&PathKey("single.txt".into())).unwrap();
    assert_eq!(single_cur.origin, Origin::External);
    assert_eq!(single_cur.snap.text.as_ref(), "before\n");
}
