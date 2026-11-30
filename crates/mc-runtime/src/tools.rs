//! The production workspace tool set: `read`, `search`, `edit`, `write`, `plan`, the session-only
//! `ask`, and the opt-in `run` tool.
//!
//! `edit` and `write` stay registered whether or not [`ToolGrants::allow_write`] is set. The
//! prompt-cache fingerprint is the serialized definitions, so dropping them would miss the cache
//! on every grant change. Dispatch refuses them instead, with the same [`mc_agent::WRITE_DENIED`]
//! text the agent loop returns before the tool runs (Plan mode's deny path).
//!
//! No tool here performs network IO. [`ToolGrants::allow_network`] is the only place a future
//! network tool may be registered; while [`NETWORK_TOOLS`] is empty the grant changes nothing.
//! `run` is a shell, gated by its approval policy, not by `allow_network`.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use mc_agent::{Tool, ToolCtx, ToolRegistry, ToolResult};
use mc_changes::{ChangeLog, UncommittedChange};
use mc_edit::{EditCtx, PatchInput, apply as apply_patch};
use mc_fs::WorkspaceFs;
use mc_store::{CallId, Store};
use mc_tools::{RunApproval, RunTool, SyntaxOutline, ToolContext, read, search, write, write_request_path};
use serde_json::{Value, json};

use crate::capture;
use crate::checklist::{ChecklistBoard, PLAN_DESCRIPTION, plan_schema};
use crate::question::{AskResponder, AskTool};

/// Network-capable tools. Empty: the registry has `read`, `search`, `edit`, `write` and optional `run`.
///
/// A name added here is registered only when [`ToolGrants::allow_network`] is set, and registration
/// fails until that tool exists. `run` is intentionally not in this list.
pub const NETWORK_TOOLS: &[&str] = &[];

/// User grants that change what the registry will run. They do not change tool definitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolGrants {
    /// When false, `edit` and `write` refuse at dispatch and do not touch the workspace.
    pub allow_write: bool,
    /// When false, [`NETWORK_TOOLS`] are not registered. None exist today.
    pub allow_network: bool,
}

impl ToolGrants {
    /// CLI, TUI and [`crate::HostConfig::new`]: edits on, network off.
    pub const fn local() -> Self {
        Self {
            allow_write: true,
            allow_network: false,
        }
    }
}

impl Default for ToolGrants {
    fn default() -> Self {
        Self::local()
    }
}

/// Exact shell commands the user approved up front. Anything else is refused.
pub struct ApprovedCommands(pub Vec<String>);

#[async_trait]
impl RunApproval for ApprovedCommands {
    fn approve(&self, command: &str, _cwd: &Path) -> bool {
        self.0.iter().any(|approved| approved == command)
    }
}

/// One of the four workspace tools, sharing a [`ToolContext`] (file store, seen-lines, path policy).
pub struct WorkspaceTool {
    name: &'static str,
    ctx: Arc<Mutex<ToolContext>>,
    next_call: Arc<AtomicU64>,
    changes: Arc<Mutex<ChangeLog>>,
    allow_write: bool,
}

impl WorkspaceTool {
    pub fn new(
        name: &'static str,
        ctx: Arc<Mutex<ToolContext>>,
        next_call: Arc<AtomicU64>,
        changes: Arc<Mutex<ChangeLog>>,
        allow_write: bool,
    ) -> Self {
        Self {
            name,
            ctx,
            next_call,
            changes,
            allow_write,
        }
    }
}

/// Production tools plus the uncommitted-change projection they write.
pub struct Workspace {
    registry: ToolRegistry,
    changes: Arc<Mutex<ChangeLog>>,
    ctx: Arc<Mutex<ToolContext>>,
}

impl Workspace {
    pub fn open(root: &Path, run_commands: Vec<String>) -> Result<Self, String> {
        Self::with_log(
            root,
            run_commands,
            Arc::new(Mutex::new(ChangeLog::new())),
            Arc::new(ChecklistBoard::new()),
        )
    }

    pub(crate) fn with_log(
        root: &Path,
        run_commands: Vec<String>,
        changes: Arc<Mutex<ChangeLog>>,
        checklist: Arc<ChecklistBoard>,
    ) -> Result<Self, String> {
        let approval =
            (!run_commands.is_empty()).then(|| Arc::new(ApprovedCommands(run_commands)) as Arc<dyn RunApproval>);
        Self::with_approval_log(root, approval, changes, checklist)
    }

    /// Explicit approval policy for `run`; `None` leaves the tool unregistered.
    /// Writes stay allowed ([`ToolGrants::local`]).
    pub(crate) fn with_approval_log(
        root: &Path,
        approval: Option<Arc<dyn RunApproval>>,
        changes: Arc<Mutex<ChangeLog>>,
        checklist: Arc<ChecklistBoard>,
    ) -> Result<Self, String> {
        Self::with_grants(root, approval, changes, checklist, ToolGrants::local(), None)
    }

    /// Like [`with_approval_log`](Self::with_approval_log) with explicit write and network grants.
    ///
    /// `edit` and `write` are always registered. Network tools are registered only when
    /// `grants.allow_network` is set; [`NETWORK_TOOLS`] is empty, so that branch adds nothing.
    /// `ask` is registered only when `ask` is `Some`. Headless callers pass `None` and the tool
    /// is absent, so a prompt cannot wait for a person.
    pub(crate) fn with_grants(
        root: &Path,
        approval: Option<Arc<dyn RunApproval>>,
        changes: Arc<Mutex<ChangeLog>>,
        checklist: Arc<ChecklistBoard>,
        grants: ToolGrants,
        ask: Option<Arc<dyn AskResponder>>,
    ) -> Result<Self, String> {
        let fs = WorkspaceFs::new(root).map_err(|error| error.to_string())?;
        let mut tools_ctx = ToolContext::new(fs, Store::default());
        tools_ctx.outlines = Some(Box::new(SyntaxOutline::new()));
        let tools_ctx = Arc::new(Mutex::new(tools_ctx));
        let next_call = Arc::new(AtomicU64::new(0));
        let mut tools = ToolRegistry::new();
        if let Some(approval) = approval {
            let run = RunTool::new(root)
                .map_err(|error| error.to_string())?
                .with_approval(approval)
                .with_workspace(tools_ctx.clone());
            tools.register(Arc::new(run)).map_err(|error| error.to_string())?;
        }
        for name in ["read", "search", "edit", "write"] {
            tools
                .register(Arc::new(WorkspaceTool::new(
                    name,
                    tools_ctx.clone(),
                    next_call.clone(),
                    Arc::clone(&changes),
                    grants.allow_write,
                )))
                .map_err(|error| error.to_string())?;
        }
        if grants.allow_network
            && let Some(name) = NETWORK_TOOLS.first()
        {
            return Err(format!("network tool `{name}` is not implemented"));
        }
        tools
            .register(Arc::new(PlanTool { board: checklist }))
            .map_err(|error| error.to_string())?;
        if let Some(ask) = ask {
            tools
                .register(Arc::new(AskTool::new(ask)))
                .map_err(|error| error.to_string())?;
        }
        Ok(Self {
            registry: tools,
            changes,
            ctx: tools_ctx,
        })
    }

    /// The shared file store and path policy, for read-only preview lookups.
    pub(crate) fn context(&self) -> Arc<Mutex<ToolContext>> {
        Arc::clone(&self.ctx)
    }

    pub fn into_registry(self) -> ToolRegistry {
        self.registry
    }

    pub fn tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.registry.get(name).cloned()
    }

    pub fn uncommitted_changes(&self) -> Vec<UncommittedChange> {
        capture::lock(&self.changes).project()
    }

    /// Drops one call from the projection. Does not modify workspace files.
    pub fn rollback_call(&self, call_id: &str) -> Vec<UncommittedChange> {
        capture::lock(&self.changes).rollback_call(call_id)
    }
}

#[async_trait]
impl Tool for WorkspaceTool {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        match self.name {
            "read" => "Read files and ranges from the workspace.",
            "search" => "Search workspace files and return edit-ready lines.",
            "write" => "Create or overwrite a workspace file after it has been read.",
            _ => "Apply a LinePatch edit to workspace files.",
        }
    }
    fn schema(&self) -> Value {
        match self.name {
            "read" => json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
            "search" => {
                json!({"type":"object","properties":{"pattern":{"type":"string"},"path":{"type":"string"},"opts":{"type":"string"}},"required":["pattern"]})
            }
            "write" => {
                json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]})
            }
            _ => json!({"type":"object","properties":{"input":{"type":"string"}},"required":["input"]}),
        }
    }
    fn parallel_safe(&self) -> bool {
        self.name == "read" || self.name == "search"
    }
    async fn execute(&self, args: Value, call: ToolCtx) -> ToolResult {
        // The agent loop refuses these first (Plan mode's deny path). This is the same
        // typed error if a caller reaches the tool without that check.
        if !self.allow_write && matches!(self.name, "edit" | "write") {
            return ToolResult::error(mc_agent::WRITE_DENIED);
        }
        let Ok(mut ctx) = self.ctx.lock() else {
            return ToolResult::error("workspace tool lock poisoned");
        };
        let call_id = self.next_call.fetch_add(1, Ordering::Relaxed) + 1;
        let arg_json = args.to_string();
        let output = match self.name {
            "read" => {
                ctx.turn = call.turn;
                read(&mut ctx, &arg_json)
            }
            "search" => {
                ctx.turn = call.turn;
                search(&mut ctx, &arg_json)
            }
            "write" => {
                ctx.turn = call.turn;
                ctx.call_id = call_id;
                let prepared =
                    write_request_path(&arg_json).and_then(|raw| capture::prepare_write(&ctx.fs, &ctx.store, &raw));
                let output = write(&mut ctx, &arg_json);
                if !output.is_error
                    && let Some(prepared) = prepared.as_ref()
                {
                    capture::record_write(&ctx.store, &self.changes, &call.call_id, prepared);
                }
                output
            }
            _ => {
                let mc_tools::ToolContext { fs, store, .. } = &mut *ctx;
                let mut edit = EditCtx::new(fs, store, CallId(call_id));
                let input = args.get("input").and_then(Value::as_str).unwrap_or("");
                let result = apply_patch(&mut edit, PatchInput::Text(input));
                let is_error = !result.is_ok();
                if result.is_ok() {
                    for file in &result.written {
                        capture::record_edit(&self.changes, &call.call_id, file);
                    }
                }
                mc_tools::ToolOutput {
                    text: result.text,
                    is_error,
                    seen: Vec::new(),
                }
            }
        };
        if output.is_error {
            ToolResult::error(output.text)
        } else {
            ToolResult::ok(output.text)
        }
    }
}

/// Delta checklist updates. The result is one status line; the full list stays on the session.
struct PlanTool {
    board: Arc<ChecklistBoard>,
}

#[async_trait]
impl Tool for PlanTool {
    fn name(&self) -> &str {
        "plan"
    }

    fn description(&self) -> &str {
        PLAN_DESCRIPTION
    }

    fn schema(&self) -> Value {
        plan_schema()
    }

    fn parallel_safe(&self) -> bool {
        false
    }

    async fn execute(&self, args: Value, _call: ToolCtx) -> ToolResult {
        match self.board.apply_plan(&args) {
            Ok(line) => ToolResult::ok(line),
            Err(error) => ToolResult::error(error.to_string()),
        }
    }
}

/// Registers the production tools for the workspace at `root`.
///
/// `run_commands` are the exact shell commands the `run` tool may execute; the tool is only registered when the
/// list is not empty. Registration order (and therefore the tool fingerprint) matches the CLI.
pub fn workspace_registry(root: &Path, run_commands: Vec<String>) -> Result<ToolRegistry, String> {
    Ok(Workspace::open(root, run_commands)?.into_registry())
}

/// Like [`workspace_registry`] with an explicit approval policy for `run`; `None` leaves the tool unregistered.
pub fn workspace_registry_with(root: &Path, approval: Option<Arc<dyn RunApproval>>) -> Result<ToolRegistry, String> {
    Ok(Workspace::with_approval_log(
        root,
        approval,
        Arc::new(Mutex::new(ChangeLog::new())),
        Arc::new(ChecklistBoard::new()),
    )?
    .into_registry())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_requires_an_exact_command_match() {
        let approved = ApprovedCommands(vec!["cargo test".into()]);
        assert!(approved.approve("cargo test", Path::new(".")));
        assert!(!approved.approve("cargo test --all", Path::new(".")));
        assert!(!approved.approve("rm -rf /", Path::new(".")));
    }

    #[test]
    fn write_and_network_grants_keep_the_same_tool_definitions() {
        let dir = tempfile::tempdir().unwrap();
        let open = |grants: ToolGrants| {
            Workspace::with_grants(
                dir.path(),
                None,
                Arc::new(Mutex::new(ChangeLog::new())),
                Arc::new(ChecklistBoard::new()),
                grants,
                None,
            )
            .unwrap()
            .into_registry()
        };
        let writes_on = open(ToolGrants {
            allow_write: true,
            allow_network: false,
        });
        let writes_off = open(ToolGrants {
            allow_write: false,
            allow_network: false,
        });
        let network_on = open(ToolGrants {
            allow_write: true,
            allow_network: true,
        });
        assert_eq!(writes_on.fingerprint(), writes_off.fingerprint());
        assert_eq!(writes_on.fingerprint(), network_on.fingerprint());
        let names: Vec<&str> = writes_on.names().collect();
        assert!(names.contains(&"read") && names.contains(&"search"));
        assert!(names.contains(&"edit") && names.contains(&"write"));
        assert!(
            NETWORK_TOOLS.is_empty(),
            "a network tool must be registered only inside the allow_network branch"
        );
        assert!(NETWORK_TOOLS.iter().all(|name| !names.contains(name)));
        assert!(
            !names.contains(&"ask"),
            "ask is registered only when a responder is supplied"
        );
    }
}
