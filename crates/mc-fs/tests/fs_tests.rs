use std::fs;
#[cfg(windows)]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::io;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::time::Duration;

use mc_core::{ErrorKind, PathKey};
use mc_fs::{
    AccessPolicy, AtomicWriteOptions, Eol, ExternalChange, FileEncoding, FsConfig, FsError, GeneratedConfig,
    GeneratedReason, ProtectedConfig, WorkspaceFs, WriteStrategy, convert_utf16_to_utf8, strip_verbatim_prefix,
};
use tempfile::TempDir;
use xxhash_rust::xxh3::xxh3_64;

fn setup_workspace() -> (TempDir, WorkspaceFs) {
    let dir = TempDir::new().expect("create temp dir");
    let fs = WorkspaceFs::new(dir.path()).expect("init WorkspaceFs");
    (dir, fs)
}

#[cfg(windows)]
fn try_symlink_file(original: &Path, link: &Path) -> bool {
    match std::os::windows::fs::symlink_file(original, link) {
        Ok(()) => true,
        Err(e) if is_windows_symlink_privilege_err(&e) => false,
        Err(e) => panic!("unexpected symlink_file error: {e}"),
    }
}

#[cfg(unix)]
fn try_symlink_file(original: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(original, link).expect("symlink_file");
    true
}

#[cfg(windows)]
fn try_symlink_dir(original: &Path, link: &Path) -> bool {
    match std::os::windows::fs::symlink_dir(original, link) {
        Ok(()) => true,
        Err(e) if is_windows_symlink_privilege_err(&e) => false,
        Err(e) => panic!("unexpected symlink_dir error: {e}"),
    }
}

#[cfg(unix)]
fn try_symlink_dir(original: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(original, link).expect("symlink_dir");
    true
}

#[cfg(windows)]
fn is_windows_symlink_privilege_err(e: &io::Error) -> bool {
    // ERROR_PRIVILEGE_NOT_HELD (1314) or PermissionDenied
    e.raw_os_error() == Some(1314) || e.kind() == io::ErrorKind::PermissionDenied
}

// ---------- Path policy & traversal ----------

#[test]
fn path_policy_normalises_relative_and_inside_absolute() {
    let (_dir, wfs) = setup_workspace();
    wfs.write_file("src\\nested\\mod.rs", b"pub fn hi() {}\n")
        .expect("write");

    let rel = wfs
        .resolve_existing_file("./src\\nested/mod.rs", AccessPolicy::WorkspaceOnly)
        .expect("resolve rel");
    assert!(rel.in_workspace);
    assert_eq!(rel.key, PathKey("src/nested/mod.rs".to_owned()));
    assert!(!rel.abs_path.to_string_lossy().starts_with(r"\\?\"));

    let abs_str = rel.abs_path.to_string_lossy().into_owned();
    let abs = wfs
        .resolve_existing_file(&abs_str, AccessPolicy::WorkspaceOnly)
        .expect("resolve abs inside workspace");
    assert!(abs.in_workspace);
    assert_eq!(abs.key, PathKey("src/nested/mod.rs".to_owned()));

    #[cfg(windows)]
    {
        let verbatim = format!(r"\\?\{abs_str}");
        let res = wfs
            .resolve_existing_file(&verbatim, AccessPolicy::WorkspaceOnly)
            .expect("resolve verbatim abs inside workspace");
        assert!(res.in_workspace);
        assert_eq!(res.key, PathKey("src/nested/mod.rs".to_owned()));
        assert!(!res.abs_path.to_string_lossy().starts_with(r"\\?\"));
    }
}

#[test]
fn strip_verbatim_handles_drive_and_unc() {
    assert_eq!(
        strip_verbatim_prefix(Path::new(r"\\?\C:\work\file.rs")),
        PathBuf::from(r"C:\work\file.rs")
    );
    assert_eq!(
        strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\file.rs")),
        PathBuf::from(r"\\server\share\file.rs")
    );
    assert_eq!(
        strip_verbatim_prefix(Path::new(r"C:\work\file.rs")),
        PathBuf::from(r"C:\work\file.rs")
    );
}

#[test]
fn refuses_parent_traversal_and_external_absolute_paths() {
    let (outside_dir, _) = setup_workspace();
    let outside_file = outside_dir.path().join("secret.txt");
    fs::write(&outside_file, b"secret").expect("write outside");

    let (_ws_dir, wfs) = setup_workspace();
    fs::create_dir_all(wfs.root().join("sub")).expect("mkdir sub");

    for bad in [
        "../secret.txt",
        "sub/../../secret.txt",
        "missing/../../secret.txt",
        "/etc/passwd",
    ] {
        let err = wfs
            .resolve_path(bad, AccessPolicy::WorkspaceOnly)
            .expect_err(&format!("expected PathEscape for {bad}"));
        assert!(
            matches!(err, FsError::PathEscape { .. }),
            "expected PathEscape for {bad}, got {err:?}"
        );
    }

    let outside_str = outside_file.to_string_lossy().into_owned();
    let err = wfs
        .read_file(&outside_str)
        .expect_err("external absolute path must be refused by default");
    assert!(matches!(err, FsError::PathEscape { .. }));

    // Allowed when explicitly opted into AllowExternal.
    let read = wfs
        .read_file_with_policy(&outside_str, AccessPolicy::AllowExternal)
        .expect("external read allowed");
    assert_eq!(read.text, "secret");
    assert!(!read.path.0.starts_with(r"\\?\"));
    assert!(!read.path.0.contains('\\'));
}

#[test]
fn refuses_non_regular_files() {
    let (_dir, wfs) = setup_workspace();
    fs::create_dir_all(wfs.root().join("adir")).expect("mkdir");

    let err = wfs.read_file("adir").expect_err("directory must be refused");
    assert!(matches!(err, FsError::NotRegularFile { .. }));

    let err = wfs
        .write_file("adir", b"nope")
        .expect_err("overwriting directory must be refused");
    assert!(matches!(err, FsError::NotRegularFile { .. }));

    #[cfg(windows)]
    {
        let err = wfs
            .read_file(r"\\.\NUL")
            .expect_err("Windows device namespace must be refused");
        assert!(matches!(err, FsError::NotRegularFile { .. }));
    }

    #[cfg(unix)]
    {
        let fifo_path = wfs.root().join("my_fifo");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("run mkfifo");
        assert!(status.success());
        let err = wfs.read_file("my_fifo").expect_err("FIFO must be refused");
        assert!(matches!(err, FsError::NotRegularFile { .. }));
    }
}

#[test]
fn refuses_symlink_escapes_and_allows_internal_symlinks() {
    let (outside_dir, _) = setup_workspace();
    let outside_file = outside_dir.path().join("outside.txt");
    fs::write(&outside_file, b"outside").expect("write outside");
    let outside_sub = outside_dir.path().join("sub");
    fs::create_dir_all(&outside_sub).expect("mkdir outside sub");
    fs::write(outside_sub.join("nested.txt"), b"nested").expect("write nested");

    let (_ws_dir, wfs) = setup_workspace();
    wfs.write_file("real/inside.txt", b"inside").expect("write inside");

    let file_link = wfs.root().join("escape_file.txt");
    if !try_symlink_file(&outside_file, &file_link) {
        eprintln!("skipping symlink escape test: OS did not grant symlink privilege");
        return;
    }

    let err = wfs
        .read_file("escape_file.txt")
        .expect_err("file symlink leaving workspace must be refused");
    assert!(matches!(err, FsError::PathEscape { .. }));

    let dir_link = wfs.root().join("escape_dir");
    if try_symlink_dir(&outside_sub, &dir_link) {
        let err = wfs
            .read_file("escape_dir/nested.txt")
            .expect_err("dir symlink leaving workspace must be refused");
        assert!(matches!(err, FsError::PathEscape { .. }));

        let err = wfs
            .write_file("escape_dir/new_dir/created.txt", b"boom")
            .expect_err("writing through escaping dir symlink must be refused");
        assert!(matches!(err, FsError::PathEscape { .. }));

        let err = wfs
            .resolve_path("escape_dir/../real/inside.txt", AccessPolicy::WorkspaceOnly)
            .expect_err("traversing through escaping symlink then .. must be refused");
        assert!(matches!(err, FsError::PathEscape { .. }));
    }

    // Dangling symlink pointing outside root must also be refused on write.
    let dangling_target = outside_dir.path().join("does_not_exist_yet.txt");
    let dangling_link = wfs.root().join("dangling_escape.txt");
    if try_symlink_file(&dangling_target, &dangling_link) {
        let err = wfs
            .write_file("dangling_escape.txt", b"escape")
            .expect_err("dangling symlink leaving workspace must be refused");
        assert!(matches!(err, FsError::PathEscape { .. }));
        assert!(!dangling_target.exists());
    }

    // Internal symlink staying within workspace is allowed.
    let internal_link = wfs.root().join("internal_link.txt");
    if try_symlink_file(&wfs.root().join("real/inside.txt"), &internal_link) {
        let res = wfs
            .read_file("internal_link.txt")
            .expect("internal symlink should succeed");
        assert_eq!(res.text, "inside");
        assert_eq!(res.path, PathKey("real/inside.txt".to_owned()));
    }
}

#[cfg(windows)]
#[test]
fn refuses_windows_junction_escape() {
    let (outside_dir, _) = setup_workspace();
    fs::write(outside_dir.path().join("secret.txt"), b"junction_secret").expect("write");

    let (_ws_dir, wfs) = setup_workspace();
    let junction_path = wfs.root().join("junc_escape");
    let status = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction_path.to_string_lossy(),
            &outside_dir.path().to_string_lossy(),
        ])
        .status()
        .expect("run mklink /J");
    assert!(status.success(), "mklink /J should work without elevation");

    let err = wfs
        .read_file("junc_escape/secret.txt")
        .expect_err("junction leaving workspace must be refused");
    assert!(matches!(err, FsError::PathEscape { .. }));

    let err = wfs
        .write_file("junc_escape/new.txt", b"escape")
        .expect_err("write via escaping junction must be refused");
    assert!(matches!(err, FsError::PathEscape { .. }));
}

// ---------- Protected paths ----------

#[test]
fn protected_paths_refuse_writes_with_reason_and_allow_reads() {
    let (_dir, wfs) = setup_workspace();
    fs::create_dir_all(wfs.root().join(".git/hooks")).expect("mkdir .git/hooks");
    fs::write(wfs.root().join(".git/config"), b"[core]\n").expect("seed .git/config");
    fs::create_dir_all(wfs.root().join(".mc")).expect("mkdir .mc");
    fs::write(wfs.root().join(".mc/settings.toml"), b"mode = \"auto\"\n").expect("seed .mc");

    // Reads are permitted.
    assert_eq!(wfs.read_file(".git/config").expect("read .git").text, "[core]\n");
    assert_eq!(
        wfs.read_file(".mc/settings.toml").expect("read .mc").text,
        "mode = \"auto\"\n"
    );

    // Writes are refused with Protected + reason.
    for path in [
        ".git/config",
        ".git/hooks/pre-commit",
        ".git",
        "vendor/sub/.git/config",
        ".mc/settings.toml",
        ".mc/new_hook.sh",
    ] {
        let err = wfs
            .write_file(path, b"modified")
            .expect_err(&format!("write to {path} should be protected"));
        assert_eq!(err.error_kind(), Some(ErrorKind::Protected));
        match err {
            FsError::Protected { reason, .. } => assert!(!reason.is_empty()),
            other => panic!("expected Protected for {path}, got {other:?}"),
        }
    }

    #[cfg(windows)]
    {
        let err = wfs
            .write_file(".GIT/config", b"x")
            .expect_err("case-insensitive .GIT must be protected on Windows");
        assert!(matches!(err, FsError::Protected { .. }));
    }

    // Custom protected configuration.
    let cfg = FsConfig {
        protected: ProtectedConfig::empty()
            .with_prefix("secrets", "contains credentials")
            .with_glob("**/*.pem", "private key material"),
        ..FsConfig::default()
    };
    let custom_wfs = WorkspaceFs::with_config(wfs.root(), cfg).expect("custom config");
    assert!(matches!(
        custom_wfs.write_file("secrets/api.key", b"x"),
        Err(FsError::Protected { .. })
    ));
    assert!(matches!(
        custom_wfs.write_file("certs/dev.pem", b"x"),
        Err(FsError::Protected { .. })
    ));
    custom_wfs
        .write_file(".mc/allowed_when_overridden.txt", b"ok")
        .expect("custom empty base overrides defaults");
}

// ---------- Encodings, binary detection, size limit ----------

#[test]
fn encodings_bom_binary_and_size_limit() {
    let (dir, _) = setup_workspace();
    let cfg = FsConfig {
        max_file_bytes: 1024,
        ..FsConfig::default()
    };
    let wfs = WorkspaceFs::with_config(dir.path(), cfg).expect("custom max bytes");

    // Plain UTF-8 LF
    let raw_lf = b"fn main() {\n    println!(\"hi\");\n}\n";
    wfs.write_file("lf.rs", raw_lf).expect("write lf");
    let res = wfs.read_file("lf.rs").expect("read lf");
    assert_eq!(res.text, "fn main() {\n    println!(\"hi\");\n}\n");
    assert!(!res.bom);
    assert_eq!(res.eol, Eol::Lf);
    assert!(res.final_newline);
    assert_eq!(res.meta.size, raw_lf.len() as u64);
    assert_eq!(res.meta.hash64, xxh3_64(raw_lf));
    assert!(res.meta.mtime.is_some());

    // UTF-8 with BOM + CRLF
    let mut raw_bom = vec![0xEF, 0xBB, 0xBF];
    raw_bom.extend_from_slice(b"line1\r\nline2\r\n");
    wfs.write_file("bom.txt", &raw_bom).expect("write bom");
    let res = wfs.read_file("bom.txt").expect("read bom");
    assert!(res.bom);
    assert_eq!(res.text, "line1\r\nline2\r\n");
    assert_eq!(res.eol, Eol::Crlf);
    assert_eq!(res.meta.size, raw_bom.len() as u64);
    assert_eq!(res.meta.hash64, xxh3_64(&raw_bom));

    // UTF-16 LE BOM -> refused for edit
    let mut utf16le = vec![0xFF, 0xFE];
    for unit in "hello UTF-16".encode_utf16() {
        utf16le.extend_from_slice(&unit.to_le_bytes());
    }
    wfs.write_file("u16le.txt", &utf16le).expect("write u16le");
    let err = wfs.read_file("u16le.txt").expect_err("utf16le refused");
    assert!(matches!(
        err,
        FsError::UnsupportedEncoding {
            encoding: FileEncoding::Utf16Le,
            ..
        }
    ));
    assert_eq!(convert_utf16_to_utf8(&utf16le).as_deref(), Some("hello UTF-16"));

    // UTF-16 BE BOM -> refused for edit
    let mut utf16be = vec![0xFE, 0xFF];
    for unit in "hello BE".encode_utf16() {
        utf16be.extend_from_slice(&unit.to_be_bytes());
    }
    wfs.write_file("u16be.txt", &utf16be).expect("write u16be");
    let err = wfs.read_file("u16be.txt").expect_err("utf16be refused");
    assert!(matches!(
        err,
        FsError::UnsupportedEncoding {
            encoding: FileEncoding::Utf16Be,
            ..
        }
    ));
    assert_eq!(convert_utf16_to_utf8(&utf16be).as_deref(), Some("hello BE"));

    // BOM-less UTF-16 LE -> refused as UTF-16
    let mut bomless_le = Vec::new();
    for unit in "hello world\n".encode_utf16() {
        bomless_le.extend_from_slice(&unit.to_le_bytes());
    }
    wfs.write_file("u16_nobom.txt", &bomless_le).expect("write");
    let err = wfs.read_file("u16_nobom.txt").expect_err("bomless u16 refused");
    assert!(matches!(
        err,
        FsError::UnsupportedEncoding {
            encoding: FileEncoding::Utf16Le,
            ..
        }
    ));

    // UTF-32 LE BOM -> refused as UTF-32 (not misread as UTF-16 LE)
    wfs.write_file("u32le.txt", &[0xFF, 0xFE, 0x00, 0x00, b'a', 0, 0, 0])
        .expect("write");
    let err = wfs.read_file("u32le.txt").expect_err("utf32le refused");
    assert!(matches!(
        err,
        FsError::UnsupportedEncoding {
            encoding: FileEncoding::Utf32Le,
            ..
        }
    ));

    // Binary file (NUL in first 8 KiB)
    wfs.write_file("bin.dat", b"PNG\x00\x01\x02").expect("write bin");
    let err = wfs.read_file("bin.dat").expect_err("binary refused");
    assert!(matches!(err, FsError::BinaryFile { .. }));

    // Invalid UTF-8
    wfs.write_file("bad_utf8.dat", &[0x80, 0x81, 0xFF, b'a'])
        .expect("write bad utf8");
    let err = wfs.read_file("bad_utf8.dat").expect_err("invalid utf8 refused");
    assert!(matches!(err, FsError::BinaryFile { .. }));

    // Size limit: 1024 ok, 1025 TooLarge
    wfs.write_file("exact.txt", &vec![b'a'; 1024]).expect("write");
    assert_eq!(wfs.read_file("exact.txt").expect("1024 ok").text.len(), 1024);

    wfs.write_file("too_big.txt", &vec![b'a'; 1025]).expect("write");
    let err = wfs.read_file("too_big.txt").expect_err("1025 too large");
    assert!(matches!(
        err,
        FsError::TooLarge {
            size: 1025,
            max_bytes: 1024,
            ..
        }
    ));

    // Verify default limit is 4 MiB.
    assert_eq!(FsConfig::default().max_file_bytes, 4 * 1024 * 1024);

    // Mixed EOL and no trailing newline.
    wfs.write_file("mixed.txt", b"a\nb\r\nc").expect("write mixed");
    let mixed = wfs.read_file("mixed.txt").expect("read mixed");
    assert_eq!(mixed.eol, Eol::Mixed);
    assert!(!mixed.final_newline);
}

#[test]
fn atomic_write_respects_create_parents_false_and_readonly() {
    let (dir, _) = setup_workspace();
    let cfg = FsConfig {
        atomic_write: AtomicWriteOptions {
            create_parents: false,
            ..AtomicWriteOptions::default()
        },
        ..FsConfig::default()
    };
    let wfs = WorkspaceFs::with_config(dir.path(), cfg).expect("init");

    let err = wfs
        .write_file("no_such_dir/file.txt", b"hi")
        .expect_err("missing parent should fail when create_parents is false");
    assert!(matches!(err, FsError::Io { .. }));

    // On Windows, a read-only target file must not be overwritten.
    #[cfg(windows)]
    {
        wfs.write_file("ro.txt", b"locked").expect("seed");
        let ro_path = wfs.root().join("ro.txt");
        let orig_perms = fs::metadata(&ro_path).expect("meta").permissions();
        let mut perms = orig_perms.clone();
        perms.set_readonly(true);
        fs::set_permissions(&ro_path, perms).expect("set readonly");

        let err = wfs
            .write_file("ro.txt", b"overwrite")
            .expect_err("readonly target should fail");
        assert!(matches!(err, FsError::Io { .. }));

        fs::set_permissions(&ro_path, orig_perms).expect("restore perms");
    }
}

// ---------- Atomic writes ----------

#[test]
fn atomic_write_leaves_no_temp_files_and_preserves_permissions() {
    let (_dir, wfs) = setup_workspace();
    let res = wfs.write_file("nested/dir/app.txt", b"v1").expect("initial write");
    assert_eq!(res.strategy, WriteStrategy::AtomicRename);
    assert_eq!(res.meta.size, 2);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = wfs.root().join("nested/dir/app.txt");
        let mut perms = fs::metadata(&p).expect("meta").permissions();
        perms.set_mode(0o750);
        fs::set_permissions(&p, perms).expect("chmod");

        wfs.write_file("nested/dir/app.txt", b"v2_longer").expect("overwrite");
        let mode = fs::metadata(&p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o750);
    }

    wfs.write_file("nested/dir/app.txt", b"v2").expect("overwrite");
    assert_eq!(wfs.read_file("nested/dir/app.txt").expect("read").text, "v2");

    // No stray temp files in nested/dir.
    let entries: Vec<_> = fs::read_dir(wfs.root().join("nested/dir"))
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["app.txt"]);
}

#[cfg(windows)]
#[test]
fn windows_sharing_violation_falls_back_to_inplace_write_with_backup() {
    use std::os::windows::fs::OpenOptionsExt;

    let (dir, _) = setup_workspace();
    let cfg = FsConfig {
        atomic_write: AtomicWriteOptions {
            create_parents: true,
            sharing_retry_delays: vec![Duration::from_millis(5), Duration::from_millis(5)],
        },
        ..FsConfig::default()
    };
    let wfs = WorkspaceFs::with_config(dir.path(), cfg).expect("init");
    wfs.write_file("locked.txt", b"original_content").expect("seed file");

    let target = wfs.root().join("locked.txt");
    // Hold FILE_SHARE_READ | FILE_SHARE_WRITE without FILE_SHARE_DELETE:
    // MoveFileExW (rename/replace) fails with ERROR_SHARING_VIOLATION (32),
    // while reading for backup and in-place write succeed.
    let _holder = OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(&target)
        .expect("open with share_mode(READ | WRITE)");

    let res = wfs
        .write_file("locked.txt", b"updated_via_fallback")
        .expect("fallback write should succeed");
    assert_eq!(res.strategy, WriteStrategy::InPlaceWithBackup);
    assert_eq!(res.meta.hash64, xxh3_64(b"updated_via_fallback"));

    drop(_holder);
    assert_eq!(
        wfs.read_file("locked.txt").expect("read back").text,
        "updated_via_fallback"
    );

    // Backup and temp files must be cleaned up.
    let entries: Vec<_> = fs::read_dir(wfs.root())
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["locked.txt"]);
}

// ---------- Generated-file detection ----------

#[test]
fn detects_generated_files_by_markers_lockfiles_and_globs() {
    let (dir, _) = setup_workspace();
    let cfg = FsConfig {
        generated: GeneratedConfig::default().with_glob("*.pb.go").with_glob("gen/**"),
        ..FsConfig::default()
    };
    let wfs = WorkspaceFs::with_config(dir.path(), cfg).expect("init");

    wfs.write_file("Cargo.lock", b"# lock\n").expect("write");
    assert!(matches!(
        wfs.detect_generated("Cargo.lock").expect("detect"),
        Some(GeneratedReason::Lockfile { .. })
    ));

    wfs.write_file("web/package-lock.json", b"{}\n").expect("write");
    assert!(matches!(
        wfs.detect_generated("web/package-lock.json").expect("detect"),
        Some(GeneratedReason::Lockfile { .. })
    ));

    wfs.write_file("api/service.pb.go", b"package api\n").expect("write");
    assert!(matches!(
        wfs.detect_generated("api/service.pb.go").expect("detect"),
        Some(GeneratedReason::Glob { .. })
    ));

    wfs.write_file("gen/schema.rs", b"pub struct S;\n").expect("write");
    assert!(matches!(
        wfs.detect_generated("gen/schema.rs").expect("detect"),
        Some(GeneratedReason::Glob { .. })
    ));

    wfs.write_file(
        "src/parser.rs",
        b"// Code generated by tool.\n// @generated\nfn p() {}\n",
    )
    .expect("write");
    assert_eq!(
        wfs.detect_generated("src/parser.rs").expect("detect"),
        Some(GeneratedReason::ContentMarker {
            marker: "@generated".to_owned(),
            line: 2,
        })
    );

    wfs.write_file("src/bindings.rs", b"/* DO NOT EDIT */\nfn b() {}\n")
        .expect("write");
    assert_eq!(
        wfs.detect_generated("src/bindings.rs").expect("detect"),
        Some(GeneratedReason::ContentMarker {
            marker: "DO NOT EDIT".to_owned(),
            line: 1,
        })
    );

    // Marker past header_lines (default 10) is ignored.
    let mut late = String::new();
    for i in 1..=12 {
        late.push_str(&format!("// line {i}\n"));
    }
    late.push_str("// @generated\n");
    wfs.write_file("src/handwritten.rs", late.as_bytes()).expect("write");
    assert_eq!(wfs.detect_generated("src/handwritten.rs").expect("detect"), None);
}

// ---------- External-change detection ----------

#[test]
fn external_change_detection_handles_unchanged_same_size_modified_and_deleted() {
    let (_dir, wfs) = setup_workspace();
    wfs.write_file("state.txt", b"alpha").expect("write");
    let read = wfs.read_file("state.txt").expect("read");

    assert_eq!(
        wfs.check_external_change("state.txt", &read.meta).expect("check"),
        ExternalChange::Unchanged
    );

    // Mtime changed without content change -> still Unchanged.
    let touched_meta = mc_fs::FileMeta {
        mtime: Some(std::time::UNIX_EPOCH),
        ..read.meta.clone()
    };
    assert_eq!(
        wfs.check_external_change("state.txt", &touched_meta)
            .expect("check mtime diff with identical hash"),
        ExternalChange::Unchanged
    );

    // Same size, likely same mtime tick, different content -> Modified!
    fs::write(wfs.root().join("state.txt"), b"omega").expect("external overwrite");
    match wfs.check_external_change("state.txt", &read.meta).expect("check") {
        ExternalChange::Modified { current } => {
            assert_eq!(current.size, 5);
            assert_eq!(current.hash64, xxh3_64(b"omega"));
            assert_ne!(current.hash64, read.meta.hash64);
        }
        other => panic!("expected Modified, got {other:?}"),
    }

    // Deleted externally -> Deleted.
    fs::remove_file(wfs.root().join("state.txt")).expect("remove");
    assert_eq!(
        wfs.check_external_change("state.txt", &read.meta)
            .expect("check deleted"),
        ExternalChange::Deleted
    );
}

// ---------- Unique-suffix resolution ----------

#[test]
fn suffix_resolution_exact_unique_ambiguous_gitignore_and_missing() {
    let (_dir, wfs) = setup_workspace();
    wfs.write_file(".gitignore", b"ignored_dir/\n")
        .expect("write gitignore");
    wfs.write_file("ignored_dir/unique_ignored.rs", b"")
        .expect("write ignored");
    wfs.write_file("crates/edit/src/apply.rs", b"").expect("write apply");
    wfs.write_file("crates/fs/src/lib.rs", b"").expect("write fs lib");
    wfs.write_file("crates/core/src/lib.rs", b"").expect("write core lib");
    wfs.write_file("crates/core/src/my_apply.rs", b"")
        .expect("write my_apply");
    wfs.write_file(".github/workflows/ci.yml", b"").expect("write ci");

    // Unique filename suffix (does not match `my_apply.rs`).
    assert_eq!(
        wfs.resolve_suffix("apply.rs").expect("unique"),
        PathKey("crates/edit/src/apply.rs".to_owned())
    );
    assert_eq!(
        wfs.resolve_suffix("src\\apply.rs").expect("multi-seg"),
        PathKey("crates/edit/src/apply.rs".to_owned())
    );

    // Hidden non-.git file found.
    assert_eq!(
        wfs.resolve_suffix("ci.yml").expect("ci.yml"),
        PathKey(".github/workflows/ci.yml".to_owned())
    );

    // Exact path wins even when another path shares the suffix.
    wfs.write_file("lib.rs", b"").expect("write root lib.rs");
    assert_eq!(
        wfs.resolve_suffix("lib.rs").expect("exact root wins"),
        PathKey("lib.rs".to_owned())
    );

    // Ambiguous suffix returns sorted candidates.
    let err = wfs.resolve_suffix("src/lib.rs").expect_err("ambiguous src/lib.rs");
    match err {
        FsError::Ambiguous { query, candidates } => {
            assert_eq!(query, "src/lib.rs");
            assert_eq!(
                candidates,
                vec![
                    PathKey("crates/core/src/lib.rs".to_owned()),
                    PathKey("crates/fs/src/lib.rs".to_owned()),
                ]
            );
        }
        other => panic!("expected Ambiguous, got {other:?}"),
    }

    // Gitignored file is not matched.
    let err = wfs
        .resolve_suffix("unique_ignored.rs")
        .expect_err("ignored file should not resolve");
    assert!(matches!(err, FsError::NotFound { .. }));

    // Escape attempt in suffix query is refused as PathEscape.
    let err = wfs.resolve_suffix("../outside.rs").expect_err("escape query refused");
    assert!(matches!(err, FsError::PathEscape { .. }));
}
