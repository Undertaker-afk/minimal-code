//! The production workspace tool set: `read`, `search`, `edit`, `write` and the opt-in `run` tool.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use mc_agent::{Tool, ToolCtx, ToolRegistry, ToolResult};
use mc_edit::{EditCtx, PatchInput, apply as apply_patch};
use mc_fs::WorkspaceFs;
use mc_store::{CallId, Store};
use mc_tools::{RunApproval, RunTool, SyntaxOutline, ToolContext, read, search, write};
use serde_json::{Value, json};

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
}

impl WorkspaceTool {
    pub fn new(name: &'static str, ctx: Arc<Mutex<ToolContext>>, next_call: Arc<AtomicU64>) -> Self {
        Self { name, ctx, next_call }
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
                write(&mut ctx, &arg_json)
            }
            _ => {
                let mc_tools::ToolContext { fs, store, .. } = &mut *ctx;
                let mut edit = EditCtx::new(fs, store, CallId(call_id));
                let input = args.get("input").and_then(Value::as_str).unwrap_or("");
                let result = apply_patch(&mut edit, PatchInput::Text(input));
                let is_error = !result.is_ok();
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

/// Registers the production tools for the workspace at `root`.
///
/// `run_commands` are the exact shell commands the `run` tool may execute; the tool is only registered when the
/// list is not empty. Registration order (and therefore the tool fingerprint) matches the CLI.
pub fn workspace_registry(root: &Path, run_commands: Vec<String>) -> Result<ToolRegistry, String> {
    let approval = (!run_commands.is_empty()).then(|| Arc::new(ApprovedCommands(run_commands)) as Arc<dyn RunApproval>);
    workspace_registry_with(root, approval)
}

/// Like [`workspace_registry`] with an explicit approval policy for `run`; `None` leaves the tool unregistered.
pub fn workspace_registry_with(root: &Path, approval: Option<Arc<dyn RunApproval>>) -> Result<ToolRegistry, String> {
    let fs = WorkspaceFs::new(root).map_err(|e| e.to_string())?;
    let mut tools_ctx = ToolContext::new(fs, Store::default());
    tools_ctx.outlines = Some(Box::new(SyntaxOutline::new()));
    let tools_ctx = Arc::new(Mutex::new(tools_ctx));
    let next_call = Arc::new(AtomicU64::new(0));
    let mut tools = ToolRegistry::new();
    if let Some(approval) = approval {
        let run = RunTool::new(root)
            .map_err(|e| e.to_string())?
            .with_approval(approval)
            .with_workspace(tools_ctx.clone());
        tools.register(Arc::new(run)).map_err(|e| e.to_string())?;
    }
    for name in ["read", "search", "edit", "write"] {
        tools
            .register(Arc::new(WorkspaceTool::new(name, tools_ctx.clone(), next_call.clone())))
            .map_err(|e| e.to_string())?;
    }
    Ok(tools)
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
}
