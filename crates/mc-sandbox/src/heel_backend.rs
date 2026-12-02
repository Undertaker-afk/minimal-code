//! The heel backend: AppContainer + job objects on Windows, Landlock + seccomp on Linux, `sandbox-exec` on macOS.
//!
//! One heel sandbox serves a session: filesystem grants are applied when it starts (on Windows they are ACL edits
//! whose cost grows with the number of files), every command is started inside it, and every connection goes
//! through the local policy proxy, which asks [`NetworkPolicyEngine::decide`]. Under heel's default `DenyAll` there
//! would be no proxy; this backend always runs one, so the kernel only lets sandboxed processes reach it.
//!
//! Grants are fixed for the life of a heel sandbox on Windows (it has no live grants). When a build cache the
//! workspace now needs (`target/` after a `Cargo.toml` appeared) is missing from them, the backend starts a fresh
//! sandbox for the next command, provided no command is still running in the old one.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures_lite::future::block_on;
use heel::{Access, Audited, DomainRequest, NetworkAuditLog, NetworkPolicy, ResolvedPath, Sandbox, SandboxConfig};

use crate::backend::{LaunchRequest, SandboxBackend, SandboxChild, SandboxError};
use crate::grants::{GrantAccess, GrantInputs, PathGrant, default_grants, is_sensitive, strip_verbatim};
use crate::policy::{ActiveGuard, NetworkPolicyEngine};
use crate::status::Guarantee;

/// What the heel backend needs to start.
#[derive(Clone, Debug)]
pub struct HeelConfig {
    /// The workspace root: the only writable place besides the build caches.
    pub workspace: PathBuf,
    /// Directory the backend owns: `scripts/` (command scripts), `cargo-home/` (the private cargo home),
    /// `cargo-target/` (the build cache of sandboxed cargo) and the audit log. Created if missing.
    pub scratch_dir: PathBuf,
    /// Decides every connection.
    pub engine: Arc<NetworkPolicyEngine>,
    /// JSON-lines decision log. Default: `<scratch_dir>/network-audit.jsonl`.
    pub audit_log: Option<PathBuf>,
    /// Directories that must never be granted (the mc config and data directories).
    pub extra_sensitive: Vec<PathBuf>,
    /// Grants beyond the detected defaults. Screened like the defaults.
    pub extra_grants: Vec<PathGrant>,
    /// What the default grants are computed from. `None` reads this process's environment (`PATH`, `CARGO_HOME`,
    /// `CARGO_TARGET_DIR`, ...). Tests pass a fixed one.
    pub grant_inputs: Option<GrantInputs>,
}

/// The policy handed to heel's proxy: ask the engine.
struct EnginePolicy(Arc<NetworkPolicyEngine>);

impl NetworkPolicy for EnginePolicy {
    async fn check(&self, request: &DomainRequest) -> bool {
        self.0.decide(request.host(), request.port()).await.allow
    }
}

type HeelSandbox = Sandbox<Audited<EnginePolicy>>;

/// Starting a command and ending it each edit one machine-wide table on Windows (the AppContainer loopback
/// exemption: read the table, change it, write it back), and two edits at once lose each other's entry, which
/// leaves a running sandbox unable to reach its own proxy. Within this process the edits take turns here: sandbox
/// start, command spawn, command end and sandbox teardown all hold it. Edits by other processes (a second session,
/// another heel user) can still collide; `docs/sandbox.md` lists that.
static LIFECYCLE: Mutex<()> = Mutex::new(());

/// A heel sandbox whose teardown takes its turn under [`LIFECYCLE`].
struct Held(Option<HeelSandbox>);

impl Held {
    fn get(&self) -> &HeelSandbox {
        self.0.as_ref().expect("the sandbox lives until it is dropped")
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        self.0.take();
    }
}

/// The running sandbox and what it was started with.
struct Running {
    sandbox: Arc<Held>,
    /// The grants heel accepted.
    grants: Vec<PathGrant>,
    /// Every path that was wanted when it started, accepted or not (so a refused one does not cause restarts).
    considered: Vec<PathBuf>,
}

/// A running heel sandbox.
pub struct HeelBackend {
    config: HeelConfig,
    workspace: PathBuf,
    /// `<scratch_dir>`: parent of `scripts/`, `cargo-home/` and the audit log.
    base: PathBuf,
    scripts: PathBuf,
    cargo_home: PathBuf,
    /// Where sandboxed `cargo` builds when the host did not set `CARGO_TARGET_DIR`.
    cargo_target: PathBuf,
    audit_log: PathBuf,
    running: Mutex<Running>,
}

impl fmt::Debug for HeelBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeelBackend")
            .field("workspace", &self.workspace)
            .field("scratch", &self.base)
            .finish_non_exhaustive()
    }
}

fn unavailable(what: &str, error: &dyn fmt::Display) -> SandboxError {
    SandboxError::Unavailable(format!("{what}: {error}"))
}

impl HeelBackend {
    /// Start the sandbox. Fails with [`SandboxError::Unavailable`] when this OS or kernel cannot run it; the caller
    /// must not fall back to running unsandboxed.
    pub fn start(config: HeelConfig) -> Result<Self, SandboxError> {
        std::fs::create_dir_all(&config.scratch_dir)
            .map_err(|e| unavailable("cannot create the scratch directory", &e))?;
        let base = strip_verbatim(
            std::fs::canonicalize(&config.scratch_dir)
                .map_err(|e| unavailable("cannot resolve the scratch directory", &e))?,
        );
        let workspace = strip_verbatim(
            std::fs::canonicalize(&config.workspace).map_err(|e| unavailable("cannot resolve the workspace", &e))?,
        );
        // Command scripts live where the sandbox can read and run them but not write them; the private cargo home is
        // a sibling it can write but not run. They are never nested, because a grant is inherited by what it holds.
        let scripts = base.join("scripts");
        std::fs::create_dir_all(&scripts).map_err(|e| unavailable("cannot create the script directory", &e))?;
        let cargo_home = base.join("cargo-home");
        std::fs::create_dir_all(&cargo_home).map_err(|e| unavailable("cannot create the private cargo home", &e))?;
        let cargo_target = base.join("cargo-target");
        std::fs::create_dir_all(&cargo_target)
            .map_err(|e| unavailable("cannot create the private cargo target directory", &e))?;
        let audit_log = config
            .audit_log
            .clone()
            .unwrap_or_else(|| base.join("network-audit.jsonl"));
        if let Some(parent) = audit_log.parent() {
            std::fs::create_dir_all(parent).map_err(|e| unavailable("cannot create the audit log directory", &e))?;
        }
        let mut backend = Self {
            config,
            workspace,
            base,
            scripts,
            cargo_home,
            cargo_target,
            audit_log,
            running: Mutex::new(Running {
                sandbox: Arc::new(Held(None)),
                grants: Vec::new(),
                considered: Vec::new(),
            }),
        };
        let running = backend.build()?;
        *backend.running.get_mut().unwrap_or_else(|e| e.into_inner()) = running;
        Ok(backend)
    }

    fn inputs(&self) -> GrantInputs {
        let mut inputs = self
            .config
            .grant_inputs
            .clone()
            .unwrap_or_else(|| GrantInputs::from_env(&self.workspace));
        inputs.workspace = self.workspace.clone();
        inputs
            .extra_sensitive
            .extend(self.config.extra_sensitive.iter().cloned());
        inputs
    }

    /// Every grant of a sandbox started now, screened, without duplicates.
    fn wanted_grants(&self) -> Vec<PathGrant> {
        let inputs = self.inputs();
        let mut grants = default_grants(&inputs);
        grants.extend(
            self.config
                .extra_grants
                .iter()
                .filter(|g| !is_sensitive(&g.path, inputs.home.as_deref(), &inputs.extra_sensitive))
                .cloned(),
        );
        grants.push(PathGrant {
            path: self.scripts.clone(),
            access: GrantAccess::ReadExec,
        });
        grants.push(PathGrant {
            path: self.cargo_home.clone(),
            access: GrantAccess::Write,
        });
        grants.push(PathGrant {
            path: self.cargo_target.clone(),
            access: GrantAccess::WriteExec,
        });
        grants
    }

    fn build(&self) -> Result<Running, SandboxError> {
        let log =
            NetworkAuditLog::file(&self.audit_log).map_err(|e| unavailable("cannot open the network audit log", &e))?;
        let mut builder = SandboxConfig::builder()
            .network(Audited::new(EnginePolicy(Arc::clone(&self.config.engine)), log))
            .working_dir(&self.workspace);
        let mut applied = Vec::new();
        let wanted = self.wanted_grants();
        let considered = wanted.iter().map(|g| g.path.clone()).collect();
        for grant in wanted {
            let Ok(path) = ResolvedPath::new(&grant.path) else {
                continue;
            };
            builder = builder.grant(path, access(grant.access));
            applied.push(grant);
        }
        let sandbox = {
            let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
            block_on(Sandbox::with_config(builder.build()))
                .map_err(|e| SandboxError::Unavailable(format!("heel could not start: {e}")))?
        };
        Ok(Running {
            sandbox: Arc::new(Held(Some(sandbox))),
            grants: applied,
            considered,
        })
    }

    /// The sandbox for the next command. A build cache the workspace needs now and the running sandbox lacks gets a
    /// fresh sandbox, unless a command is still running in the old one (it keeps it alive).
    fn sandbox_for_next_command(&self) -> Result<Arc<Held>, SandboxError> {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let idle = Arc::strong_count(&running.sandbox) == 1;
        if idle {
            let missing = default_grants(&self.inputs())
                .into_iter()
                .filter(|wanted| wanted.access == GrantAccess::WriteExec)
                .any(|wanted| !running.considered.contains(&wanted.path));
            if missing {
                let fresh = self.build()?;
                *running = fresh;
            }
        }
        Ok(Arc::clone(&running.sandbox))
    }

    /// The grants in force (after screening and de-duplication).
    pub fn grants(&self) -> Vec<PathGrant> {
        self.running.lock().unwrap_or_else(|e| e.into_inner()).grants.clone()
    }

    /// The JSON-lines file every proxied connection decision is written to.
    pub fn audit_log(&self) -> &Path {
        &self.audit_log
    }

    /// The policy engine behind the proxy.
    pub fn engine(&self) -> &Arc<NetworkPolicyEngine> {
        &self.config.engine
    }
}

fn access(grant: GrantAccess) -> Access {
    match grant {
        GrantAccess::Read => Access::READ,
        GrantAccess::ReadExec => Access::READ | Access::EXEC,
        GrantAccess::Write => Access::WRITE,
        GrantAccess::WriteExec => Access::WRITE | Access::EXEC,
    }
}

impl SandboxBackend for HeelBackend {
    fn name(&self) -> &'static str {
        "heel"
    }

    fn guarantee(&self) -> Guarantee {
        Guarantee::Jailed
    }

    fn scratch_dir(&self) -> &Path {
        &self.scripts
    }

    fn spawn(&self, request: LaunchRequest<'_>) -> Result<Box<dyn SandboxChild>, SandboxError> {
        let launch = |what: &str, error: &dyn fmt::Display| SandboxError::Launch(format!("{what}: {error}"));
        let sandbox = self.sandbox_for_next_command()?;
        let guard = self.config.engine.track(request.context.clone());
        let program = request.program.to_string_lossy().into_owned();
        let args: Vec<String> = request.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let mut command = sandbox
            .get()
            .command(program)
            .args(args)
            // A `\\?\` verbatim directory makes cmd.exe fall back to the Windows directory.
            .current_dir(strip_verbatim(request.cwd.to_path_buf()))
            .stdin(heel::StdioConfig::Piped)
            .stdout(heel::StdioConfig::Piped)
            .stderr(heel::StdioConfig::Piped);
        for (key, value) in request.env {
            let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else {
                continue;
            };
            command = command.env(key, value);
        }
        // The user's cargo cache is neither readable nor writable here; builds use a private one.
        command = command.env("CARGO_HOME", self.cargo_home.to_string_lossy());
        if !request
            .env
            .iter()
            .any(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case("CARGO_TARGET_DIR"))
        {
            command = command.env("CARGO_TARGET_DIR", self.cargo_target.to_string_lossy());
        }
        let child = {
            let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
            block_on(command.spawn()).map_err(|e| launch("heel refused to start the process", &e))?
        };
        Ok(Box::new(HeelChild {
            child: Some(child),
            _guard: guard,
            _sandbox: Arc::clone(&sandbox),
        }))
    }
}

struct HeelChild {
    /// `None` only while dropping, so the child goes away under [`LIFECYCLE`].
    child: Option<heel::Child>,
    _guard: ActiveGuard,
    /// Keeps the sandbox (its proxy and grants) alive while the process runs.
    _sandbox: Arc<Held>,
}

impl HeelChild {
    fn child(&mut self) -> &mut heel::Child {
        self.child.as_mut().expect("the child lives until it is dropped")
    }
}

impl SandboxChild for HeelChild {
    fn id(&self) -> u32 {
        self.child.as_ref().map_or(0, heel::Child::id)
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.child()
            .take_stdin()
            .map(|f: File| Box::new(f) as Box<dyn Write + Send>)
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child()
            .take_stdout()
            .map(|f: File| Box::new(f) as Box<dyn Read + Send>)
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child()
            .take_stderr()
            .map(|f: File| Box::new(f) as Box<dyn Read + Send>)
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        let status = self.child().try_wait().map_err(io::Error::other)?;
        Ok(status.map(|s| s.code().unwrap_or(1)))
    }

    fn kill(&mut self) -> io::Result<()> {
        let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        self.child().kill().map_err(io::Error::other)
    }
}

impl Drop for HeelChild {
    fn drop(&mut self) {
        let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
        }
    }
}
