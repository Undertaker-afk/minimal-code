//! Sandboxed mode of the `run` tool as the runtime and the front-ends see it (PLAN.md §19.3, `docs/sandbox.md`).
//!
//! * [`SandboxControl`]: one per host. Knows the effective mode (a session override, else the saved
//!   `sandbox_mode`), starts the OS sandbox lazily on the first sandboxed command, reports the honest
//!   [`Guarantee`] and hands commands to it. It is the `run` tool's [`RunSandbox`].
//! * The network policy lives in `mc-sandbox`. Unknown hosts are put to the user as an
//!   [`ApprovalKind::Network`](crate::ApprovalKind::Network) approval; see [`crate::approval`].
//! * `SandboxHandle` (crate-private): the saved `sandbox_mode`, `network_allow` and `network_deny` shared by every
//!   host built from one config file, so a settings change applies to the next command and an "always allow" answer
//!   is written back to the settings file.

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, RwLock},
    time::Duration,
};

use mc_sandbox::{
    Guarantee, NetworkAsker, NetworkPolicyEngine, NetworkRules, PolicyOptions, RuleSnapshot, SandboxBackend,
    SandboxError,
};
use mc_settings::{
    DEFAULT_NETWORK_ASK_TIMEOUT_SECS, EffectiveSettings, Paths, SandboxMode, Settings, SettingsStore, project_key,
};
use mc_tools::RunSandbox;

#[derive(Debug)]
struct Shared {
    mode: RwLock<SandboxMode>,
    rules: NetworkRules,
    timeout_secs: RwLock<u64>,
}

/// Shared, refreshable view of the sandbox fields of the user settings.
#[derive(Clone, Debug)]
pub(crate) struct SandboxHandle(Arc<Shared>);

static HANDLES: LazyLock<Mutex<HashMap<PathBuf, SandboxHandle>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

impl SandboxHandle {
    fn build(persist_to: Option<PathBuf>) -> Self {
        let mut rules = NetworkRules::default();
        if let Some(file) = persist_to {
            let store = SettingsStore::new(file);
            rules = rules.with_persist(move |snapshot: &RuleSnapshot| {
                // "Always allow" / "always deny": merge into the saved document. A failed write only means the
                // answer is not remembered next session; this session keeps it in memory.
                if let Ok(current) = store.load() {
                    let _ = store.update(current.revision, |settings| {
                        settings.network_allow = snapshot.allow.clone();
                        settings.network_deny = snapshot.deny.clone();
                        Ok(())
                    });
                }
            });
        }
        Self(Arc::new(Shared {
            mode: RwLock::new(SandboxMode::default()),
            rules,
            timeout_secs: RwLock::new(DEFAULT_NETWORK_ASK_TIMEOUT_SECS),
        }))
    }

    /// The process-wide handle for `config_file`, seeded from `initial` when first created.
    pub(crate) fn shared_for(config_file: &Path, initial: Option<&Settings>) -> Self {
        let mut handles = HANDLES.lock().unwrap_or_else(|error| error.into_inner());
        handles
            .entry(config_file.to_path_buf())
            .or_insert_with(|| {
                let handle = Self::build(Some(config_file.to_path_buf()));
                if let Some(settings) = initial {
                    handle.refresh(settings);
                }
                handle
            })
            .clone()
    }

    /// A handle that is not shared with anything and persists nothing, for hosts built from an
    /// [`EffectiveSettings`] snapshot.
    pub(crate) fn detached(effective: &EffectiveSettings) -> Self {
        let handle = Self::build(None);
        *handle.0.mode.write().unwrap_or_else(|e| e.into_inner()) = effective.sandbox_mode;
        handle
            .0
            .rules
            .replace(effective.network_allow.clone(), effective.network_deny.clone());
        *handle.0.timeout_secs.write().unwrap_or_else(|e| e.into_inner()) = effective.network_ask_timeout_secs;
        handle
    }

    pub(crate) fn refresh(&self, settings: &Settings) {
        *self.0.mode.write().unwrap_or_else(|e| e.into_inner()) = settings.sandbox_mode;
        self.0
            .rules
            .replace(settings.network_allow.clone(), settings.network_deny.clone());
        *self.0.timeout_secs.write().unwrap_or_else(|e| e.into_inner()) = settings.network_ask_timeout_secs();
    }

    fn mode(&self) -> SandboxMode {
        *self.0.mode.read().unwrap_or_else(|e| e.into_inner())
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(*self.0.timeout_secs.read().unwrap_or_else(|e| e.into_inner()))
    }
}

/// What the sandbox is doing right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SandboxState {
    /// Unsandboxed mode: commands run as the user.
    Off,
    /// Sandboxed mode, but no command has run yet; the sandbox starts with the first one (or
    /// [`SandboxControl::start`]).
    NotStarted,
    /// The OS sandbox is running and confines every command.
    Active {
        /// Backend name, `heel`.
        backend: &'static str,
    },
    /// Sandboxed mode, but the sandbox could not start. Commands fail; nothing runs unsandboxed.
    Failed(String),
}

/// A snapshot for the status line and the settings dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxStatus {
    /// The effective mode: a session override, else the saved `sandbox_mode`.
    pub mode: SandboxMode,
    /// `jailed` only while the OS sandbox is actually running; `rules_only` otherwise (including before its first
    /// start and after a failed start).
    pub guarantee: Guarantee,
    /// Why, in detail.
    pub state: SandboxState,
    /// Where the JSON-lines network decision log is written.
    pub audit_log: PathBuf,
}

enum Slot {
    Stopped,
    Active(Arc<dyn SandboxBackend>),
    Failed(String),
}

/// What a starter needs.
pub struct StartRequest {
    /// The workspace root.
    pub workspace: PathBuf,
    /// The session's sandbox data directory (scripts, private cargo home, audit log).
    pub data_dir: PathBuf,
    /// The policy engine the backend's proxy must consult.
    pub engine: Arc<NetworkPolicyEngine>,
    /// Directories that must never be granted.
    pub sensitive: Vec<PathBuf>,
}

type Starter = dyn Fn(StartRequest) -> Result<Arc<dyn SandboxBackend>, SandboxError> + Send + Sync;

/// The sandbox of one host: mode, lifecycle, status and the network policy engine.
pub struct SandboxControl {
    handle: SandboxHandle,
    session_mode: Mutex<Option<SandboxMode>>,
    root: PathBuf,
    data_dir: PathBuf,
    sensitive: Vec<PathBuf>,
    engine: Arc<NetworkPolicyEngine>,
    slot: Mutex<Slot>,
    starter: Arc<Starter>,
}

impl fmt::Debug for SandboxControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxControl")
            .field("root", &self.root)
            .field("mode", &self.mode())
            .finish_non_exhaustive()
    }
}

impl SandboxControl {
    pub(crate) fn new(
        handle: SandboxHandle,
        root: PathBuf,
        paths: &Paths,
        session_mode: Option<SandboxMode>,
        starter: Arc<Starter>,
    ) -> Arc<Self> {
        let engine = NetworkPolicyEngine::new(handle.0.rules.clone(), None, PolicyOptions::default());
        let data_dir = paths.data_dir().join("sandbox").join(directory_name(&root));
        Arc::new(Self {
            handle,
            session_mode: Mutex::new(session_mode),
            root,
            data_dir,
            sensitive: vec![paths.config_dir().to_path_buf(), paths.data_dir().to_path_buf()],
            engine,
            slot: Mutex::new(Slot::Stopped),
            starter,
        })
    }

    /// The control for hosts that really sandbox: the heel backend.
    pub(crate) fn heel(
        handle: SandboxHandle,
        root: PathBuf,
        paths: &Paths,
        session_mode: Option<SandboxMode>,
    ) -> Arc<Self> {
        Self::new(handle, root, paths, session_mode, Arc::new(start_heel))
    }

    /// A control with a test backend instead of heel.
    #[doc(hidden)]
    pub fn with_starter_for_tests(root: PathBuf, paths: &Paths, mode: SandboxMode, starter: Arc<Starter>) -> Arc<Self> {
        let handle = SandboxHandle::build(None);
        *handle.0.mode.write().unwrap_or_else(|e| e.into_inner()) = mode;
        Self::new(handle, root, paths, None, starter)
    }

    /// The effective mode: the session override when set, else the saved `sandbox_mode`.
    pub fn mode(&self) -> SandboxMode {
        let session = *self.session_mode.lock().unwrap_or_else(|e| e.into_inner());
        session.unwrap_or_else(|| self.handle.mode())
    }

    /// Override the mode for this session only (`None` goes back to the saved setting). Switching to
    /// unsandboxed releases the sandbox once its running commands are gone; the next sandboxed command starts a
    /// fresh one.
    pub fn set_session_mode(&self, mode: Option<SandboxMode>) {
        *self.session_mode.lock().unwrap_or_else(|e| e.into_inner()) = mode;
        if self.mode() == SandboxMode::Unsandboxed {
            *self.slot() = Slot::Stopped;
        }
    }

    /// The network policy engine. Tests and front-ends can read its rules; the session installs the asker.
    pub fn engine(&self) -> &Arc<NetworkPolicyEngine> {
        &self.engine
    }

    pub(crate) fn set_asker(&self, asker: Arc<dyn NetworkAsker>) {
        self.engine.set_asker(Some(asker));
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The honest status. Cheap and non-blocking: it never starts the sandbox.
    pub fn status(&self) -> SandboxStatus {
        let mode = self.mode();
        let (guarantee, state) = match (mode, &*self.slot()) {
            (SandboxMode::Unsandboxed, _) => (Guarantee::RulesOnly, SandboxState::Off),
            (SandboxMode::Sandboxed, Slot::Active(backend)) => (
                backend.guarantee(),
                SandboxState::Active {
                    backend: backend.name(),
                },
            ),
            (SandboxMode::Sandboxed, Slot::Failed(why)) => (Guarantee::RulesOnly, SandboxState::Failed(why.clone())),
            (SandboxMode::Sandboxed, Slot::Stopped) => (Guarantee::RulesOnly, SandboxState::NotStarted),
        };
        SandboxStatus {
            mode,
            guarantee,
            state,
            audit_log: self.data_dir.join("network-audit.jsonl"),
        }
    }

    /// The guarantee level alone: `Jailed` or `RulesOnly`.
    pub fn guarantee(&self) -> Guarantee {
        self.status().guarantee
    }

    /// Start the sandbox now instead of at the first command, so [`status`](Self::status) settles. Blocking: on
    /// Windows it applies file ACLs, which takes about 100 µs per file in a granted writable tree. Call it from a
    /// blocking thread. A no-op in unsandboxed mode.
    pub fn start(&self) -> Result<(), SandboxError> {
        match self.mode() {
            SandboxMode::Unsandboxed => Ok(()),
            SandboxMode::Sandboxed => self.ensure_started().map(|_| ()),
        }
    }

    fn ensure_started(&self) -> Result<Arc<dyn SandboxBackend>, SandboxError> {
        self.engine.set_ask_timeout(self.handle.timeout());
        let mut slot = self.slot();
        if let Slot::Active(backend) = &*slot {
            return Ok(Arc::clone(backend));
        }
        let started = (self.starter)(StartRequest {
            workspace: self.root.clone(),
            data_dir: self.data_dir.clone(),
            engine: Arc::clone(&self.engine),
            sensitive: self.sensitive.clone(),
        });
        match started {
            Ok(backend) => {
                *slot = Slot::Active(Arc::clone(&backend));
                Ok(backend)
            }
            Err(error) => {
                *slot = Slot::Failed(error.to_string());
                Err(error)
            }
        }
    }
}

impl RunSandbox for SandboxControl {
    fn backend(&self) -> Result<Option<Arc<dyn SandboxBackend>>, String> {
        match self.mode() {
            SandboxMode::Unsandboxed => Ok(None),
            SandboxMode::Sandboxed => self.ensure_started().map(Some).map_err(|error| error.to_string()),
        }
    }
}

fn start_heel(request: StartRequest) -> Result<Arc<dyn SandboxBackend>, SandboxError> {
    let backend = mc_sandbox::HeelBackend::start(mc_sandbox::HeelConfig {
        workspace: request.workspace,
        audit_log: Some(request.data_dir.join("network-audit.jsonl")),
        scratch_dir: request.data_dir,
        engine: request.engine,
        extra_sensitive: request.sensitive,
        extra_grants: Vec::new(),
        grant_inputs: None,
    })?;
    Ok(Arc::new(backend))
}

/// A stable, filesystem-safe directory name for a workspace: FNV-1a of its project key.
fn directory_name(root: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in project_key(root).bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_sandbox::{LaunchRequest, SandboxChild, Unavailable};

    fn paths(dir: &Path) -> Paths {
        Paths::new(dir.join("data"), dir.join("config"))
    }

    fn failing() -> Arc<Starter> {
        Arc::new(|_| Err(SandboxError::Unavailable("no sandbox on this machine".into())))
    }

    #[derive(Debug)]
    struct Fake;

    impl SandboxBackend for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn guarantee(&self) -> Guarantee {
            Guarantee::Jailed
        }

        fn scratch_dir(&self) -> &Path {
            Path::new("")
        }

        fn spawn(&self, _request: LaunchRequest<'_>) -> Result<Box<dyn SandboxChild>, SandboxError> {
            Err(SandboxError::Launch("fake".into()))
        }
    }

    #[test]
    fn unsandboxed_mode_runs_unsandboxed_and_reports_rules_only() {
        let dir = tempfile::tempdir().unwrap();
        let control = SandboxControl::with_starter_for_tests(
            dir.path().to_path_buf(),
            &paths(dir.path()),
            SandboxMode::Unsandboxed,
            failing(),
        );
        assert!(control.backend().unwrap().is_none());
        let status = control.status();
        assert_eq!(
            (status.mode, status.guarantee, status.state),
            (SandboxMode::Unsandboxed, Guarantee::RulesOnly, SandboxState::Off)
        );
    }

    #[test]
    fn a_sandbox_that_cannot_start_fails_the_command_and_never_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let control = SandboxControl::with_starter_for_tests(
            dir.path().to_path_buf(),
            &paths(dir.path()),
            SandboxMode::Sandboxed,
            failing(),
        );
        assert_eq!(control.status().state, SandboxState::NotStarted);
        let error = control
            .backend()
            .expect_err("sandboxed mode must fail, not return Ok(None)");
        assert!(error.contains("no sandbox on this machine"), "{error}");
        let status = control.status();
        assert_eq!(status.guarantee, Guarantee::RulesOnly);
        assert!(matches!(status.state, SandboxState::Failed(_)));
        assert!(control.start().is_err());
        let _ = Unavailable::new("unused");
    }

    #[test]
    fn a_running_sandbox_is_jailed_and_a_session_override_switches_it_off() {
        let dir = tempfile::tempdir().unwrap();
        let control = SandboxControl::with_starter_for_tests(
            dir.path().to_path_buf(),
            &paths(dir.path()),
            SandboxMode::Sandboxed,
            Arc::new(|_| Ok(Arc::new(Fake) as Arc<dyn SandboxBackend>)),
        );
        assert!(control.backend().unwrap().is_some());
        let status = control.status();
        assert_eq!(status.guarantee, Guarantee::Jailed);
        assert_eq!(status.state, SandboxState::Active { backend: "fake" });
        assert_eq!(status.guarantee.as_str(), "jailed");

        control.set_session_mode(Some(SandboxMode::Unsandboxed));
        assert!(control.backend().unwrap().is_none());
        assert_eq!(control.status().guarantee, Guarantee::RulesOnly);
        assert_eq!(control.status().guarantee.as_str(), "rules_only");

        control.set_session_mode(None);
        assert_eq!(control.mode(), SandboxMode::Sandboxed);
        assert!(control.backend().unwrap().is_some(), "a fresh sandbox starts again");
    }

    #[test]
    fn the_data_directory_is_stable_per_workspace_and_inside_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let a = directory_name(dir.path());
        assert_eq!(a, directory_name(dir.path()));
        assert_ne!(a, directory_name(&dir.path().join("other")));
        assert_eq!(a.len(), 16);
    }
}
