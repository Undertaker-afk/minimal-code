//! Agent construction shared by every front-end: model registry, project instructions, provider and tools.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use mc_agent::{Agent, AgentConfig, Budget, NullLedger};
use mc_changes::{ChangeLog, UncommittedChange};
use mc_llm::Provider;
use mc_tokens::{ModelRegistry, ModelSpec};
use mc_tools::{RunApproval, RunSandbox};

use crate::{
    capture,
    checklist::ChecklistBoard,
    provider::{ProviderFactory, registry_provider_factory},
    question::AskResponder,
    tasks::{TaskBoard, TaskLimits, TaskTool},
    title::{ModelTitleGenerator, TitleGenerator},
    tools::{ToolGrants, Workspace},
};

/// What a subagent is built for. See [`AgentHost::build_child_agent`].
#[derive(Default)]
pub(crate) struct ChildSpec {
    /// A `review` role: adds the review system note.
    pub review: bool,
    /// An `implement` role: the child's own checkout root and the log its edits are recorded in.
    pub checkout: Option<(PathBuf, Arc<Mutex<ChangeLog>>)>,
}

/// Failure while persisting a project command grant (PLAN.md §19, §23.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectStoreError {
    /// The settings document changed since this session read it. Nothing was written.
    RevisionConflict {
        /// Revision this session tried to replace.
        expected: u64,
        /// Revision found on disk.
        actual: u64,
    },
    /// The grant could not be saved.
    Failed,
}

/// User-owned per-project command allowlist. Project defaults cannot implement this.
pub trait ProjectCommandStore: Send + Sync {
    /// Persist `command` as an exact grant for this session's workspace.
    fn remember(&self, command: &str) -> Result<(), ProjectStoreError>;
    /// Remove `command` from the persisted grant. `Ok(false)` when it was absent.
    fn forget(&self, command: &str) -> Result<bool, ProjectStoreError>;
}

/// Project instruction files, first match wins (relative to the workspace root).
const INSTRUCTION_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

/// Loads a `models.toml`, with the error text the CLI has always printed. A sibling `<stem>.local.toml`
/// (e.g. `models.local.toml`, git-ignored) is overlaid when present; it is the place for provider keys.
pub fn load_registry(path: impl AsRef<Path>) -> Result<ModelRegistry, String> {
    let path = path.as_ref();
    let mut registry = ModelRegistry::load(path).map_err(|e| format!("models config: {e}"))?;
    let local = local_overlay_path(path);
    if local.is_file() {
        let overlay = ModelRegistry::load(&local).map_err(|e| format!("models config {}: {e}", local.display()))?;
        registry.merge(overlay);
    }
    Ok(registry)
}

fn local_overlay_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{stem}.local.toml"))
}

/// Everything needed to host an agent on one workspace.
#[derive(Clone)]
pub struct HostConfig {
    /// Workspace root; tools cannot reach outside it.
    pub root: PathBuf,
    pub registry: ModelRegistry,
    /// Initial model id (a key of `registry`).
    pub model: String,
    /// Skip `AGENTS.md` / `CLAUDE.md` project instructions.
    pub bare: bool,
    /// Hard USD cap; needs a priced model.
    pub max_usd: Option<f64>,
    /// Exact shell commands the `run` tool may execute. Empty = the tool is not registered.
    pub run_commands: Vec<String>,
    /// Session hosts only: register `run` even without an allowlist and ask the user, through
    /// [`SessionEvent::ApprovalRequested`](crate::SessionEvent::ApprovalRequested), before any command that is not
    /// in `run_commands` (PLAN.md §22.1.2). Off by default: the CLI keeps its allowlist-only behaviour.
    pub approve_commands: bool,
    /// Model id for the optional `title` role (PLAN.md §21.9). `None` keeps titles local; no network call.
    pub title_model: Option<String>,
    /// How providers are created. Defaults to [`registry_provider_factory`] over the registry's `[providers]`.
    pub providers: ProviderFactory,
    /// When set, `Remember::Project` writes exact commands here. Absent for allowlist-only hosts.
    pub project_grants: Option<Arc<dyn ProjectCommandStore>>,
    /// Workspace edits. [`HostConfig::new`] leaves this on so the CLI, the TUI and tests keep
    /// editing files. [`HostConfig::from_settings`] copies the user `allow_write` grant, which
    /// defaults to denied. The tools stay registered either way; dispatch refuses them when this
    /// is false (see [`mc_agent::WRITE_DENIED`]).
    pub allow_write: bool,
    /// Network tools. None are registered today ([`crate::tools::NETWORK_TOOLS`] is empty), so
    /// this grant does not change the tool list. A future network tool is omitted when this is
    /// false. `run` is not a network tool.
    pub allow_network: bool,
    /// Sandboxed `run`: where commands execute and what the network policy allows. `None` (the default of
    /// [`HostConfig::new`], so the CLI, the TUI and tests) runs every command unsandboxed, as before.
    /// [`HostConfig::from_settings`] and [`RuntimeSettings::host_config`](crate::RuntimeSettings::host_config) set it.
    pub sandbox: Option<Arc<crate::sandbox::SandboxControl>>,
}

impl HostConfig {
    pub fn new(root: impl Into<PathBuf>, registry: ModelRegistry, model: impl Into<String>) -> Self {
        let providers = registry_provider_factory(registry.providers.clone());
        Self {
            root: root.into(),
            registry,
            model: model.into(),
            bare: false,
            max_usd: None,
            run_commands: Vec::new(),
            approve_commands: false,
            title_model: None,
            providers,
            project_grants: None,
            // Explicit: a settings-built host copies PermissionSettings, whose default is denied.
            // Local hosts (CLI, TUI, desktop callers of `new`, tests) keep edits on.
            allow_write: true,
            allow_network: false,
            sandbox: None,
        }
    }

    /// Like [`HostConfig::new`] but reads the registry from a `models.toml`.
    pub fn from_models_file(
        root: impl Into<PathBuf>,
        models: impl AsRef<Path>,
        model: impl Into<String>,
    ) -> Result<Self, String> {
        Ok(Self::new(root, load_registry(models)?, model))
    }
}

/// A provider and config prepared off-thread, ready to be applied to an idle agent.
pub struct ModelSwitch {
    model: String,
    provider: Arc<dyn Provider>,
    config: AgentConfig,
}

impl ModelSwitch {
    pub fn model(&self) -> &str {
        &self.model
    }
}

/// Builds agents (and switches their model) for one workspace. Cheap to share behind an `Arc`.
pub struct AgentHost {
    root: PathBuf,
    registry: ModelRegistry,
    model: String,
    instructions: Option<String>,
    max_usd: Option<f64>,
    run_commands: Vec<String>,
    allow_write: bool,
    allow_network: bool,
    sandbox: Option<Arc<crate::sandbox::SandboxControl>>,
    providers: ProviderFactory,
    /// Built once here (off the UI thread in the session constructors). `None` means local fallback titles.
    title_generator: Option<Arc<dyn TitleGenerator>>,
    changes: Arc<Mutex<ChangeLog>>,
    checklist: Arc<ChecklistBoard>,
    tasks: Arc<TaskBoard>,
    /// Store of the most recently built agent, read by the edit-preview resolver.
    preview_ctx: Mutex<Option<Arc<Mutex<mc_tools::ToolContext>>>>,
}

impl AgentHost {
    /// Validates the model id and reads the project instructions.
    pub fn new(mut config: HostConfig) -> Result<Self, String> {
        config.model = config
            .registry
            .resolve_id(&config.model)
            .ok_or_else(|| format!("unknown model `{}`", config.model))?
            .to_owned();
        let instructions = if config.bare {
            None
        } else {
            INSTRUCTION_FILES
                .iter()
                .find_map(|p| std::fs::read_to_string(config.root.join(p)).ok())
        };
        // An unavailable title model is not fatal: fall back to the prompt without a network call.
        let title_generator = config.title_model.as_deref().and_then(|model| {
            let spec = config.registry.models.get(model)?;
            match (config.providers)(spec) {
                Ok(provider) => {
                    Some(Arc::new(ModelTitleGenerator::new(model.to_owned(), provider)) as Arc<dyn TitleGenerator>)
                }
                Err(_) => None,
            }
        });
        Ok(Self {
            root: config.root,
            registry: config.registry,
            model: config.model,
            instructions,
            max_usd: config.max_usd,
            run_commands: config.run_commands,
            allow_write: config.allow_write,
            allow_network: config.allow_network,
            sandbox: config.sandbox,
            providers: config.providers,
            title_generator,
            changes: Arc::new(Mutex::new(ChangeLog::new())),
            checklist: Arc::new(ChecklistBoard::new()),
            tasks: Arc::new(TaskBoard::new(TaskLimits::default())),
            preview_ctx: Mutex::new(None),
        })
    }

    /// The sandbox of this host, when it has one (settings-built hosts do).
    pub fn sandbox(&self) -> Option<&Arc<crate::sandbox::SandboxControl>> {
        self.sandbox.as_ref()
    }

    fn run_sandbox(&self) -> Option<Arc<dyn RunSandbox>> {
        self.sandbox.clone().map(|control| control as Arc<dyn RunSandbox>)
    }

    pub(crate) fn tasks(&self) -> &Arc<TaskBoard> {
        &self.tasks
    }

    pub(crate) fn preview_context(&self) -> Option<Arc<Mutex<mc_tools::ToolContext>>> {
        self.preview_ctx.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn checklist(&self) -> &Arc<ChecklistBoard> {
        &self.checklist
    }

    /// Replaces the projection (resume). Does not touch workspace files.
    pub(crate) fn install_changes(&self, changes: Vec<UncommittedChange>) {
        let mut log = capture::lock(&self.changes);
        *log = ChangeLog::new();
        for change in changes {
            log.record(change);
        }
    }

    /// Successful `edit` and `write` effects, in apply order.
    pub fn uncommitted_changes(&self) -> Vec<UncommittedChange> {
        capture::lock(&self.changes).project()
    }

    /// Drops one call from the projection. Does not read or write workspace files.
    ///
    /// This is not undo. Restoring bytes is [`crate::Session::undo_call`].
    pub fn rollback_uncommitted(&self, call_id: &str) -> Vec<UncommittedChange> {
        capture::lock(&self.changes).rollback_call(call_id)
    }

    /// Drops one path from a call's projection. Does not read or write workspace files.
    ///
    /// This is not undo. Restoring one file is [`crate::Session::undo_path`].
    pub fn rollback_uncommitted_path(&self, call_id: &str, relative_path: &str) -> Option<UncommittedChange> {
        capture::lock(&self.changes).rollback_path(call_id, relative_path)
    }

    /// Restores one call, or one of its paths, then drops those records.
    /// The session holds its state lock for the duration.
    pub(crate) fn undo_recorded(
        &self,
        call_id: &str,
        path: Option<&str>,
    ) -> Result<crate::undo::UndoReport, crate::undo::UndoFailure> {
        crate::undo::restore(&self.changes, &self.root, call_id, path)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn registry(&self) -> &ModelRegistry {
        &self.registry
    }

    /// The model new agents start with.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Spec of the initial model.
    pub fn spec(&self) -> &ModelSpec {
        self.registry
            .models
            .get(&self.model)
            .expect("model validated in AgentHost::new")
    }

    /// Every configured model id, sorted.
    pub fn model_ids(&self) -> Vec<String> {
        self.registry.models.keys().cloned().collect()
    }

    /// Optional generator for the `title` role; `None` means local fallback titles.
    pub fn title_generator(&self) -> Option<Arc<dyn TitleGenerator>> {
        self.title_generator.clone()
    }

    /// Builds the provider (may read files and the environment) and the tools, then the [`Agent`].
    pub fn build_agent(&self) -> Result<Agent, String> {
        self.build_agent_with(None)
    }

    /// Like [`build_agent`](Self::build_agent) with an explicit `run` approval policy that replaces the
    /// `run_commands` allowlist (the policy is responsible for honouring it).
    ///
    /// `ask` stays unregistered. Sessions use [`build_agent_with_ask`](Self::build_agent_with_ask).
    pub fn build_agent_with(&self, approval: Option<Arc<dyn RunApproval>>) -> Result<Agent, String> {
        self.build_agent_with_ask(approval, None)
    }

    /// Like [`build_agent_with`](Self::build_agent_with) and registers `ask` when `ask` is `Some`.
    ///
    /// `None` is the CLI and TUI path: the tool is absent, so a prompt cannot wait for a person.
    pub(crate) fn build_agent_with_ask(
        &self,
        approval: Option<Arc<dyn RunApproval>>,
        ask: Option<Arc<dyn AskResponder>>,
    ) -> Result<Agent, String> {
        let has_ask = ask.is_some();
        let provider = (self.providers)(self.spec())?;
        let mut cfg = AgentConfig::from_registry(&self.registry, &self.model, self.instructions.clone())
            .map_err(|e| e.to_string())?;
        cfg.budget = Budget {
            max_usd: self.max_usd,
            ..Budget::default()
        };
        let grants = ToolGrants {
            allow_write: self.allow_write,
            allow_network: self.allow_network,
        };
        let workspace = match approval {
            Some(approval) => Workspace::with_grants_sandboxed(
                &self.root,
                Some(approval),
                Arc::clone(&self.changes),
                Arc::clone(&self.checklist),
                grants,
                ask,
                self.run_sandbox(),
            )?,
            None => {
                let approval = (!self.run_commands.is_empty()).then(|| {
                    Arc::new(crate::tools::ApprovedCommands(self.run_commands.clone())) as Arc<dyn RunApproval>
                });
                Workspace::with_grants_sandboxed(
                    &self.root,
                    approval,
                    Arc::clone(&self.changes),
                    Arc::clone(&self.checklist),
                    grants,
                    ask,
                    self.run_sandbox(),
                )?
            }
        };
        *self.preview_ctx.lock().unwrap_or_else(|e| e.into_inner()) = Some(workspace.context());
        let seen_invalidator = workspace.seen_invalidator();
        let mut tools = workspace.into_registry();
        if has_ask {
            tools
                .register(Arc::new(TaskTool::new(Arc::clone(&self.tasks))))
                .map_err(|e| e.to_string())?;
        }
        let mut agent = Agent::new(provider, tools, cfg, Arc::new(NullLedger)).map_err(|e| e.to_string())?;
        agent.set_allow_write(self.allow_write);
        agent.set_seen_invalidator(seen_invalidator);
        Ok(agent)
    }

    /// Builds a subagent with its own change log and checklist, so it cannot touch the parent's.
    ///
    /// Read-only roles get plan-mode tools (`read`, `search`, `plan`) over the session root; `review` adds a
    /// one-line system note. An `implement` child gets `read`, `search`, `edit`, `write` and `plan` rooted at its
    /// own checkout and records its edits in `changes`; it has no `run`, `ask` or `task`.
    pub(crate) fn build_child_agent(&self, spec: ChildSpec) -> Result<Agent, String> {
        let provider = (self.providers)(self.spec())?;
        let mut cfg = AgentConfig::from_registry(&self.registry, &self.model, self.instructions.clone())
            .map_err(|e| e.to_string())?;
        cfg.budget = Budget {
            max_usd: self.max_usd,
            ..Budget::default()
        };
        let writable = spec.checkout.is_some();
        let grants = ToolGrants {
            allow_write: writable,
            allow_network: false,
        };
        let (root, changes) = match spec.checkout {
            Some((root, changes)) => (root, changes),
            None => (self.root.clone(), Arc::new(Mutex::new(ChangeLog::new()))),
        };
        let workspace = Workspace::with_grants(&root, None, changes, Arc::new(ChecklistBoard::new()), grants, None)?;
        let seen_invalidator = workspace.seen_invalidator();
        let tools = workspace.into_registry();
        let mut agent = Agent::new(provider, tools, cfg, Arc::new(NullLedger)).map_err(|e| e.to_string())?;
        agent.set_allow_write(writable);
        agent.set_plan_mode(!writable);
        agent.set_seen_invalidator(seen_invalidator);
        if spec.review {
            agent.push_system_note("Review the code and report findings; do not propose edits.");
        }
        if writable {
            agent.push_system_note(
                "You work in an isolated copy of the project. Make the requested change there, then report what you changed in a few lines. The user decides whether it is applied.",
            );
        }
        Ok(agent)
    }

    /// Whether the host lets agents edit files.
    pub(crate) fn writes_allowed(&self) -> bool {
        self.allow_write
    }

    /// The session's uncommitted change log.
    pub(crate) fn change_log(&self) -> &Arc<Mutex<ChangeLog>> {
        &self.changes
    }

    /// First half of a model switch: resolves the spec and builds the provider. Blocking; safe to run on any
    /// thread. Returns `None` when `id` is already the agent's model.
    pub fn prepare_switch(&self, current: &str, id: &str) -> Result<Option<ModelSwitch>, String> {
        if current == id {
            return Ok(None);
        }
        let resolved = self
            .registry
            .resolve_id(id)
            .ok_or_else(|| format!("unknown model `{id}`"))?;
        let spec = self.registry.require(resolved).map_err(|e| e.to_string())?;
        let config = AgentConfig::from_registry(&self.registry, resolved, self.instructions.clone())
            .map_err(|e| e.to_string())?;
        Ok(Some(ModelSwitch {
            model: resolved.to_owned(),
            provider: (self.providers)(spec)?,
            config,
        }))
    }

    /// Second half of a model switch; keeps the conversation, usage and budget.
    pub fn apply_switch(&self, agent: &mut Agent, switch: ModelSwitch) -> Result<(), String> {
        agent
            .switch_model(switch.provider, switch.config)
            .map_err(|e| e.to_string())
    }

    /// Switches `agent` to model `id` (no-op when it already uses it).
    pub fn switch_model(&self, agent: &mut Agent, id: &str) -> Result<(), String> {
        match self.prepare_switch(&agent.config().model, id)? {
            Some(switch) => self.apply_switch(agent, switch),
            None => Ok(()),
        }
    }
}
