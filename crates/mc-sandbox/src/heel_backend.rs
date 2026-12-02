//! The heel backend: AppContainer + job objects on Windows, Landlock + seccomp on Linux, `sandbox-exec` on macOS.
//!
//! One heel sandbox serves a whole session: filesystem grants are applied once (on Windows they are ACL edits whose
//! cost grows with the number of files), every command is started inside it, and every connection goes through the
//! local policy proxy, which asks [`NetworkPolicyEngine::decide`]. Under heel's default `DenyAll` there would be no
//! proxy; this backend always runs one, so the kernel only lets sandboxed processes reach it.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_lite::future::block_on;
use heel::{Access, Audited, DomainRequest, NetworkAuditLog, NetworkPolicy, ResolvedPath, Sandbox, SandboxConfig};

use crate::backend::{LaunchRequest, SandboxBackend, SandboxChild, SandboxError};
use crate::grants::{GrantAccess, GrantInputs, PathGrant, default_grants, strip_verbatim};
use crate::policy::{ActiveGuard, NetworkPolicyEngine};
use crate::status::Guarantee;

/// What the heel backend needs to start.
#[derive(Clone, Debug)]
pub struct HeelConfig {
    /// The workspace root: the only writable place besides the build caches.
    pub workspace: PathBuf,
    /// Directory the backend owns: command scripts, the private cargo home, the audit log. Created if missing.
    pub scratch_dir: PathBuf,
    /// Decides every connection.
    pub engine: Arc<NetworkPolicyEngine>,
    /// JSON-lines decision log. Default: `<scratch_dir>/network-audit.jsonl`.
    pub audit_log: Option<PathBuf>,
    /// Directories that must never be granted (the mc config and data directories).
    pub extra_sensitive: Vec<PathBuf>,
    /// Grants beyond the detected defaults. Screened like the defaults.
    pub extra_grants: Vec<PathGrant>,
}

/// The policy handed to heel's proxy: ask the engine.
struct EnginePolicy(Arc<NetworkPolicyEngine>);

impl NetworkPolicy for EnginePolicy {
    async fn check(&self, request: &DomainRequest) -> bool {
        self.0.decide(request.host(), request.port()).await.allow
    }
}

type HeelSandbox = Sandbox<Audited<EnginePolicy>>;

/// A running heel sandbox.
pub struct HeelBackend {
    sandbox: Arc<HeelSandbox>,
    engine: Arc<NetworkPolicyEngine>,
    scratch: PathBuf,
    cargo_home: PathBuf,
    grants: Vec<PathGrant>,
    audit_log: PathBuf,
}

impl fmt::Debug for HeelBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeelBackend")
            .field("scratch", &self.scratch)
            .field("grants", &self.grants.len())
            .finish_non_exhaustive()
    }
}

impl HeelBackend {
    /// Start the sandbox. Fails with [`SandboxError::Unavailable`] when this OS or kernel cannot run it; the caller
    /// must not fall back to running unsandboxed.
    pub fn start(config: HeelConfig) -> Result<Self, SandboxError> {
        let unavailable = |what: &str, error: &dyn fmt::Display| SandboxError::Unavailable(format!("{what}: {error}"));
        std::fs::create_dir_all(&config.scratch_dir).map_err(|e| unavailable("cannot create the scratch directory", &e))?;
        let scratch = strip_verbatim(
            std::fs::canonicalize(&config.scratch_dir).map_err(|e| unavailable("cannot resolve the scratch directory", &e))?,
        );
        let workspace = strip_verbatim(
            std::fs::canonicalize(&config.workspace).map_err(|e| unavailable("cannot resolve the workspace", &e))?,
        );
        let cargo_home = scratch.join("cargo-home");
        std::fs::create_dir_all(&cargo_home).map_err(|e| unavailable("cannot create the private cargo home", &e))?;
        let audit_log = config.audit_log.clone().unwrap_or_else(|| scratch.join("network-audit.jsonl"));
        if let Some(parent) = audit_log.parent() {
            std::fs::create_dir_all(parent).map_err(|e| unavailable("cannot create the audit log directory", &e))?;
        }
        let log = NetworkAuditLog::file(&audit_log).map_err(|e| unavailable("cannot open the network audit log", &e))?;

        let mut inputs = GrantInputs::from_env(&workspace);
        inputs.extra_sensitive = config.extra_sensitive.clone();
        let mut grants = default_grants(&inputs);
        grants.extend(config.extra_grants.iter().cloned());
        grants.push(PathGrant {
            path: scratch.clone(),
            access: GrantAccess::Read,
        });
        grants.push(PathGrant {
            path: cargo_home.clone(),
            access: GrantAccess::Write,
        });

        let mut builder = SandboxConfig::builder()
            .network(Audited::new(EnginePolicy(Arc::clone(&config.engine)), log))
            .working_dir(&workspace);
        let mut applied = Vec::new();
        for grant in grants {
            let Ok(path) = ResolvedPath::new(&grant.path) else {
                continue;
            };
            builder = builder.grant(path, access(grant.access));
            applied.push(grant);
        }
        let sandbox = block_on(Sandbox::with_config(builder.build()))
            .map_err(|e| SandboxError::Unavailable(format!("heel could not start: {e}")))?;
        Ok(Self {
            sandbox: Arc::new(sandbox),
            engine: config.engine,
            scratch,
            cargo_home,
            grants: applied,
            audit_log,
        })
    }

    /// The grants in force (after screening and de-duplication).
    pub fn grants(&self) -> &[PathGrant] {
        &self.grants
    }

    /// The JSON-lines file every proxied connection decision is written to.
    pub fn audit_log(&self) -> &Path {
        &self.audit_log
    }

    /// The policy engine behind the proxy.
    pub fn engine(&self) -> &Arc<NetworkPolicyEngine> {
        &self.engine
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
        &self.scratch
    }

    fn spawn(&self, request: LaunchRequest<'_>) -> Result<Box<dyn SandboxChild>, SandboxError> {
        let launch = |what: &str, error: &dyn fmt::Display| SandboxError::Launch(format!("{what}: {error}"));
        let guard = self.engine.track(request.context.clone());
        let program = request.program.to_string_lossy().into_owned();
        let args: Vec<String> = request.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let mut command = self
            .sandbox
            .command(program)
            .args(args)
            .current_dir(request.cwd)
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
        let child = block_on(command.spawn()).map_err(|e| launch("heel refused to start the process", &e))?;
        Ok(Box::new(HeelChild {
            child,
            _guard: guard,
            _sandbox: Arc::clone(&self.sandbox),
        }))
    }
}

struct HeelChild {
    child: heel::Child,
    _guard: ActiveGuard,
    /// Keeps the sandbox (its proxy and grants) alive while the process runs.
    _sandbox: Arc<HeelSandbox>,
}

impl SandboxChild for HeelChild {
    fn id(&self) -> u32 {
        self.child.id()
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.child.take_stdin().map(|f: File| Box::new(f) as Box<dyn Write + Send>)
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child.take_stdout().map(|f: File| Box::new(f) as Box<dyn Read + Send>)
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child.take_stderr().map(|f: File| Box::new(f) as Box<dyn Read + Send>)
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        let status = self.child.try_wait().map_err(io::Error::other)?;
        Ok(status.map(|s| s.code().unwrap_or(1)))
    }

    fn kill(&mut self) -> io::Result<()> {
        self.child.kill().map_err(io::Error::other)
    }
}

impl Drop for HeelChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}
