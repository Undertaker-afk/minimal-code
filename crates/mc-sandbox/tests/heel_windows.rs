//! The heel backend on Windows, started directly (no exec session). The session-level tests are in
//! `crates/mc-exec/tests/sandbox.rs`.
#![cfg(windows)]

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

use mc_sandbox::{
    GrantInputs, HeelBackend, HeelConfig, LaunchContext, LaunchRequest, NetworkPolicyEngine, NetworkRules,
    PolicyOptions, SandboxBackend,
};

struct Fixture {
    _root: tempfile::TempDir,
    workspace: PathBuf,
    backend: HeelBackend,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("ws")).unwrap();
    let workspace = mc_sandbox::grants::strip_verbatim(std::fs::canonicalize(root.path().join("ws")).unwrap());
    let engine = NetworkPolicyEngine::new(NetworkRules::default(), None, PolicyOptions::default());
    let backend = HeelBackend::start(HeelConfig {
        workspace: workspace.clone(),
        scratch_dir: root.path().join("scratch"),
        engine,
        audit_log: None,
        extra_sensitive: Vec::new(),
        extra_grants: Vec::new(),
        grant_inputs: Some(GrantInputs {
            workspace: workspace.clone(),
            ..GrantInputs::default()
        }),
    })
    .expect("the heel sandbox starts on this machine");
    Fixture {
        _root: root,
        workspace,
        backend,
    }
}

/// Run a batch body with exactly `env` and return (exit code, stdout).
fn run(f: &Fixture, env: &[(&str, String)], body: &str) -> (Option<i32>, String) {
    let script = f.backend.scratch_dir().join("t.cmd");
    std::fs::write(&script, format!("@echo off\r\n{body}\r\n")).unwrap();
    let args = vec![
        OsString::from("/d"),
        OsString::from("/c"),
        OsString::from("call"),
        script.into_os_string(),
    ];
    let program = PathBuf::from(r"C:\Windows\System32\cmd.exe");
    let env: Vec<(OsString, OsString)> = env
        .iter()
        .map(|(k, v)| (OsString::from(*k), OsString::from(v)))
        .chain([(OsString::from("SystemRoot"), OsString::from(r"C:\Windows"))])
        .collect();
    let mut child = f
        .backend
        .spawn(LaunchRequest {
            program: &program,
            args: &args,
            cwd: &f.workspace,
            env: &env,
            context: LaunchContext::default(),
        })
        .expect("spawn");
    let mut out = String::new();
    child.take_stdout().unwrap().read_to_string(&mut out).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    (child.try_wait().unwrap(), out.trim().to_owned())
}

#[test]
fn the_backend_reports_a_real_sandbox() {
    let f = fixture();
    assert_eq!(f.backend.name(), "heel");
    assert_eq!(f.backend.guarantee(), mc_sandbox::Guarantee::Jailed);
    assert!(f.backend.audit_log().ends_with("network-audit.jsonl"));
}

#[test]
fn cargo_gets_a_private_home_and_target_unless_the_caller_sets_the_target() {
    let f = fixture();
    let base = f.backend.scratch_dir().parent().unwrap().to_path_buf();
    let (_, out) = run(&f, &[], "echo %CARGO_HOME%\r\necho %CARGO_TARGET_DIR%");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(Path::new(lines[0]), base.join("cargo-home"), "{out}");
    assert_eq!(Path::new(lines[1]), base.join("cargo-target"), "{out}");

    let (_, out) = run(
        &f,
        &[("CARGO_TARGET_DIR", r"D:\my\target".to_owned())],
        "echo %CARGO_TARGET_DIR%",
    );
    assert_eq!(out, r"D:\my\target", "a target the caller chose is respected");
}

#[test]
fn the_private_target_is_writable_and_executable_but_the_scripts_are_not_writable() {
    let f = fixture();
    let base = f.backend.scratch_dir().parent().unwrap().to_path_buf();
    let target = base.join("cargo-target");
    // Copy a system program into the target directory and run it from there: write + execute.
    let (code, out) = run(
        &f,
        &[],
        &format!(
            "copy C:\\Windows\\System32\\whoami.exe \"{t}\\w.exe\" >nul 2>&1\r\n\"{t}\\w.exe\" /? >nul 2>&1\r\necho ran=%errorlevel%",
            t = target.display()
        ),
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(
        target.join("w.exe").is_file(),
        "the sandbox could not write to its target directory: {out}"
    );
    assert!(
        out.contains("ran=0"),
        "the program written there must be runnable: {out}"
    );

    let scripts = f.backend.scratch_dir().to_path_buf();
    let (_, out) = run(&f, &[], &format!("echo x> \"{}\\planted.cmd\" 2>&1", scripts.display()));
    assert!(
        !scripts.join("planted.cmd").exists(),
        "the sandbox wrote into its script directory: {out}"
    );
}

#[test]
fn a_sandbox_that_cannot_start_reports_unavailable_instead_of_running() {
    let engine = NetworkPolicyEngine::new(NetworkRules::default(), None, PolicyOptions::default());
    let missing = std::env::temp_dir()
        .join("mc-sandbox-test-no-such-workspace")
        .join("nested");
    let error = HeelBackend::start(HeelConfig {
        workspace: missing,
        scratch_dir: std::env::temp_dir().join(format!("mc-sandbox-test-{}", std::process::id())),
        engine,
        audit_log: None,
        extra_sensitive: Vec::new(),
        extra_grants: Vec::new(),
        grant_inputs: None,
    })
    .expect_err("a workspace that does not exist cannot be sandboxed");
    assert!(matches!(error, mc_sandbox::SandboxError::Unavailable(_)), "{error}");
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("mc-sandbox-test-{}", std::process::id())));
}
