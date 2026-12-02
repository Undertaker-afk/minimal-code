//! Sandboxed execution on the real OS sandbox (heel). Windows only: the commands are `cmd.exe` batch lines and the
//! sandbox is an AppContainer. Linux and macOS compile this crate but the sandbox tests there are not written yet.
//!
//! Tests that need the real internet or that are slow are `#[ignore]`; run them with
//! `cargo test -p mc-exec --test sandbox -- --ignored`.
#![cfg(windows)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use mc_exec::{Outcome, SandboxLaunch, Session};
use mc_sandbox::{
    GrantInputs, HeelBackend, HeelConfig, LaunchContext, NetworkAnswer, NetworkAsk, NetworkAsker, NetworkPolicyEngine,
    NetworkRules, PolicyOptions,
};

/// Answers every question the same way and records it.
struct Scripted {
    answer: Option<NetworkAnswer>,
    asked: Mutex<Vec<NetworkAsk>>,
}

impl Scripted {
    fn new(answer: Option<NetworkAnswer>) -> Arc<Self> {
        Arc::new(Self {
            answer,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<NetworkAsk> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl NetworkAsker for Scripted {
    async fn ask(&self, ask: NetworkAsk) -> Option<NetworkAnswer> {
        self.asked.lock().unwrap().push(ask);
        self.answer
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    workspace: PathBuf,
    scratch: PathBuf,
    /// A build cache outside the workspace, granted write + execute.
    target: PathBuf,
    session: Session,
    backend: HeelBackend,
    asker: Arc<Scripted>,
}

fn fixture(answer: Option<NetworkAnswer>, allow: &[&str]) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let workspace = std::fs::canonicalize(root.path().join("ws")).unwrap_or_else(|_| {
        std::fs::create_dir_all(root.path().join("ws")).unwrap();
        std::fs::canonicalize(root.path().join("ws")).unwrap()
    });
    let workspace = PathBuf::from(workspace.to_string_lossy().trim_start_matches(r"\\?\"));
    let scratch = root.path().join("scratch");
    let target = root.path().join("tgt");
    std::fs::create_dir_all(&target).unwrap();
    let asker = Scripted::new(answer);
    let engine = NetworkPolicyEngine::new(
        NetworkRules::new(allow.iter().map(|s| (*s).to_owned()).collect(), vec![]),
        Some(asker.clone()),
        PolicyOptions {
            ask_timeout: Duration::from_secs(20),
            ..PolicyOptions::default()
        },
    );
    let backend = HeelBackend::start(HeelConfig {
        workspace: workspace.clone(),
        scratch_dir: scratch.clone(),
        engine,
        audit_log: None,
        extra_sensitive: Vec::new(),
        extra_grants: Vec::new(),
        // The developer's own CARGO_TARGET_DIR can be gigabytes; granting it would make every test wait for ACLs.
        grant_inputs: Some(GrantInputs {
            workspace: workspace.clone(),
            home: std::env::var_os("USERPROFILE").map(PathBuf::from),
            path_var: std::env::var_os("PATH"),
            cargo_target_dir: Some(target.clone()),
            ..GrantInputs::default()
        }),
    })
    .expect("the heel sandbox starts on this machine");
    Fixture {
        _root: root,
        workspace,
        scratch,
        target,
        session: Session::new().unwrap(),
        backend,
        asker,
    }
}

impl Fixture {
    /// Run a `cmd.exe` batch body in the sandbox; returns (exit code, output).
    fn run(&self, command: &str) -> (i32, String) {
        self.run_for(command, Duration::from_secs(90))
    }

    fn run_for(&self, command: &str, wait: Duration) -> (i32, String) {
        let outcome = self
            .session
            .start_sandboxed(
                command,
                &self.workspace,
                Some(wait),
                None,
                SandboxLaunch {
                    backend: &self.backend,
                    context: LaunchContext {
                        command: command.to_owned(),
                        call_id: Some("call-1".into()),
                        scope: Some(1),
                    },
                },
            )
            .expect("the command starts");
        match outcome {
            Outcome::Finished { exit_code, output, .. } => (exit_code, output.text()),
            Outcome::Running { output_so_far, .. } => panic!("still running after {wait:?}: {}", output_so_far.text()),
        }
    }
}

fn curl(url: &str) -> String {
    // The sandbox sets HTTP(S)_PROXY, which curl honours; --noproxy is never given here.
    format!("curl.exe -sS -m 25 -o NUL -w \"code=%{{http_code}}\" {url}")
}

#[test]
fn the_workspace_is_writable_and_nothing_outside_it_is() {
    let f = fixture(None, &[]);
    let (code, out) = f.run("echo inside> inside.txt\ntype inside.txt");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("inside"), "{out}");
    assert!(f.workspace.join("inside.txt").is_file());

    // The user's profile, the workspace's parent and the system drive root are all out of reach.
    let profile = std::env::var("USERPROFILE").unwrap();
    let probe = format!("mc-sandbox-escape-{}.txt", std::process::id());
    let escape_home = Path::new(&profile).join(&probe);
    let escape_parent = f.workspace.parent().unwrap().join(&probe);
    let (_, out) = f.run(&format!(
        "echo x> \"{}\"\necho x> \"{}\"\necho x> \"C:\\{probe}\"\nexit /b 0",
        escape_home.display(),
        escape_parent.display()
    ));
    assert!(!escape_home.exists(), "wrote into the user profile: {out}");
    assert!(!escape_parent.exists(), "wrote next to the workspace: {out}");
    assert!(
        !Path::new(&format!("C:\\{probe}")).exists(),
        "wrote to the drive root: {out}"
    );
    assert!(
        out.to_lowercase().contains("denied") || out.contains("cannot"),
        "the writes must fail loudly: {out}"
    );
}

#[test]
fn credentials_and_the_profile_are_not_readable() {
    let f = fixture(None, &[]);
    let profile = std::env::var("USERPROFILE").unwrap();
    let (_, out) = f.run(&format!(
        "dir \"{profile}\\.ssh\" 2>&1\ndir \"{profile}\\.claude\" 2>&1\ndir \"{profile}\\Desktop\" 2>&1"
    ));
    let lower = out.to_lowercase();
    assert!(
        lower.matches("denied").count() + lower.matches("not found").count() + lower.matches("cannot find").count()
            >= 3,
        "{out}"
    );
}

#[test]
fn an_unknown_host_asks_with_the_command_and_a_denial_blocks_it() {
    let f = fixture(Some(NetworkAnswer::DenyOnce), &[]);
    let (_, out) = f.run(&curl("http://mc-sandbox-unknown.invalid/index.html"));
    assert!(out.contains("403"), "a denied host answers 403 from the proxy: {out}");
    let asked = f.asker.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].host, "mc-sandbox-unknown.invalid");
    assert_eq!(asked[0].port, 80);
    assert!(asked[0].command.contains("curl.exe"), "{:?}", asked[0]);
    assert_eq!(asked[0].call_id.as_deref(), Some("call-1"));
    assert_eq!(asked[0].scope, Some(1));

    // The answer is remembered for the run: the same host is not asked twice.
    let (_, out) = f.run(&curl("http://mc-sandbox-unknown.invalid/other"));
    assert!(out.contains("403"), "{out}");
    assert_eq!(f.asker.asked().len(), 1);
}

#[test]
fn an_allowed_unknown_host_passes_the_policy() {
    // The host does not exist, so the proxy cannot connect: but it got past the policy (not a 403).
    let f = fixture(Some(NetworkAnswer::AllowOnce), &[]);
    let (_, out) = f.run(&curl("http://mc-sandbox-allowed.invalid/"));
    assert!(!out.contains("code=403"), "{out}");
    assert_eq!(f.asker.asked().len(), 1);
}

#[test]
fn an_allowlisted_host_is_not_asked_and_a_denylisted_one_is_refused() {
    let f = fixture(Some(NetworkAnswer::AllowAlways), &["listed.invalid"]);
    f.backend.engine().rules().add_deny("blocked.invalid");
    let (_, out) = f.run(&curl("http://listed.invalid/"));
    assert!(!out.contains("code=403"), "{out}");
    let (_, out) = f.run(&curl("http://blocked.invalid/"));
    assert!(out.contains("code=403"), "{out}");
    assert!(f.asker.asked().is_empty(), "{:?}", f.asker.asked());
}

#[test]
fn the_metadata_address_is_refused_even_when_allowlisted() {
    let f = fixture(Some(NetworkAnswer::AllowAlways), &["169.254.169.254"]);
    let (_, out) = f.run(&curl("http://169.254.169.254/latest/meta-data/"));
    assert!(out.contains("code=403"), "{out}");
    assert!(f.asker.asked().is_empty());
}

#[test]
fn a_direct_connection_that_bypasses_the_proxy_fails() {
    let f = fixture(Some(NetworkAnswer::AllowAlways), &["93.184.216.34"]);
    // 93.184.216.34 is allowlisted, so any success would be through a path that is not the proxy. With the proxy
    // bypassed the OS must refuse the connection outright.
    let (code, out) = f.run("curl.exe -sS -m 8 --noproxy * -o NUL http://93.184.216.34/");
    assert_ne!(code, 0, "a direct connection must not work: {out}");
    assert!(f.asker.asked().is_empty(), "the policy never saw it");
}

#[test]
#[ignore = "records a known limit (docs/sandbox.md): the AppContainer's loopback exemption lets it reach the host's loopback services"]
fn a_service_on_the_hosts_loopback_is_reachable_directly_or_not() {
    // Records what the sandbox can do to the host's own loopback services, which no proxy rule can govern. The
    // proxy itself listens on loopback, so the container needs the exemption, and heel's applies to every port.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let f = fixture(None, &[]);
    let (code, out) = f.run(&format!(
        "curl.exe -sS -m 8 --noproxy * -o NUL http://127.0.0.1:{port}/"
    ));
    let reached = listener.accept().is_ok();
    eprintln!("loopback from the sandbox: curl exit {code}, listener saw a connection: {reached} ({out})");
    assert!(
        reached,
        "heel now blocks direct loopback connections: update the known limits in docs/sandbox.md and make this test assert the opposite"
    );
}

#[test]
fn git_status_works_in_the_sandbox() {
    let f = fixture(None, &[]);
    let host_git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&f.workspace)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    host_git(&["init", "-q"]);
    std::fs::write(f.workspace.join("a.txt"), "a").unwrap();
    let (code, out) = f.run("git status --short");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("a.txt"), "{out}");
}

#[test]
fn a_small_cargo_build_works_in_the_sandbox() {
    let f = fixture(None, &[]);
    std::fs::create_dir_all(f.workspace.join("src")).unwrap();
    std::fs::write(
        f.workspace.join("Cargo.toml"),
        "[package]\nname = \"hello\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        f.workspace.join("src").join("main.rs"),
        "fn main() { println!(\"built-in-sandbox\"); }\n",
    )
    .unwrap();
    // The build cache is outside the workspace and granted write + execute, as CARGO_TARGET_DIR is when it is set.
    let build = format!(
        "set CARGO_TARGET_DIR={}\ncargo build --offline 2>&1",
        f.target.display()
    );
    let (code, out) = f.run_for(&build, Duration::from_secs(240));
    assert_eq!(code, 0, "{out}");
    let exe = f.target.join("debug").join("hello.exe");
    assert!(exe.is_file(), "{out}");
    let (code, out) = f.run(&format!("\"{}\"", exe.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("built-in-sandbox"), "{out}");
    assert!(
        f.scratch.join("cargo-home").is_dir(),
        "builds use the private cargo home"
    );
}

#[test]
#[ignore = "needs the real internet and Schannel TLS inside the sandbox"]
fn an_allowlisted_host_succeeds_through_the_proxy_over_https() {
    let f = fixture(None, &[]);
    let (code, out) = f.run(&curl("https://index.crates.io/config.json"));
    eprintln!("curl https://index.crates.io via the proxy: exit {code}: {out}");
    assert!(out.contains("code=200"), "{out}");
    assert!(
        f.asker.asked().is_empty(),
        "index.crates.io is on the default allowlist"
    );
}

#[test]
#[ignore = "needs the real internet"]
fn an_allowlisted_host_succeeds_through_the_proxy_over_http() {
    let f = fixture(None, &["example.com"]);
    let (code, out) = f.run(&curl("http://example.com/"));
    eprintln!("curl http://example.com via the proxy: exit {code}: {out}");
    assert!(out.contains("code=200"), "{out}");
}

#[test]
#[ignore = "needs the real internet (crates.io) and cargo's TLS inside the sandbox"]
fn cargo_can_fetch_a_dependency_through_the_proxy() {
    let f = fixture(None, &[]);
    std::fs::create_dir_all(f.workspace.join("src")).unwrap();
    std::fs::write(
        f.workspace.join("Cargo.toml"),
        "[package]\nname = \"dep\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nitoa = \"1\"\n",
    )
    .unwrap();
    std::fs::write(
        f.workspace.join("src").join("main.rs"),
        "fn main() { let mut b = itoa::Buffer::new(); println!(\"{}\", b.format(7)); }\n",
    )
    .unwrap();
    let (code, out) = f.run_for("set CARGO_TARGET_DIR=\ncargo build 2>&1", Duration::from_secs(240));
    eprintln!("cargo build with a crates.io dependency in the sandbox: exit {code}\n{out}");
    assert_eq!(code, 0, "{out}");
}
