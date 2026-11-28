//! Approved local command execution and bounded output (PLAN.md §7.5).

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mc_agent::{Tool, ToolCtx, ToolResult};
use mc_exec::{JobId, Outcome, Session};
use serde_json::{Value, json};

use crate::diagnostics::{anchor_diagnostics, normalize_workspace_paths, seen_line_count};
use crate::{ToolContext, ToolOutput};

const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const MAX_TIMEOUT_MS: u64 = 240_000;
const DISPLAY_LINES: usize = 200;

/// Explicit policy hook. An approval UI can implement this; the default denies all commands.
#[async_trait]
pub trait RunApproval: Send + Sync {
    fn approve(&self, command: &str, cwd: &Path) -> bool;

    /// Per-call form the tool actually awaits; an interactive host overrides it to wait for the user. Must resolve
    /// (deny) when `call.cancel` fires. Defaults to the synchronous [`approve`](Self::approve).
    async fn approve_call(&self, command: &str, cwd: &Path, _call: &ToolCtx) -> bool {
        self.approve(command, cwd)
    }
}

struct DenyCommands;
#[async_trait]
impl RunApproval for DenyCommands {
    fn approve(&self, _command: &str, _cwd: &Path) -> bool {
        false
    }
}

/// The generic local developer command tool. Commands always run from the workspace root.
pub struct RunTool {
    root: std::path::PathBuf,
    session: Session,
    approval: Arc<dyn RunApproval>,
    /// Shared session store. The parent CLI registry decides whether to attach it.
    workspace: Option<Arc<Mutex<ToolContext>>>,
}

impl RunTool {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, mc_exec::Error> {
        Ok(Self {
            root: root.as_ref().to_path_buf(),
            session: Session::new()?,
            approval: Arc::new(DenyCommands),
            workspace: None,
        })
    }

    pub fn with_approval(mut self, approval: Arc<dyn RunApproval>) -> Self {
        self.approval = approval;
        self
    }

    /// Record compiler source lines in this session's snapshot store.
    ///
    /// The parent owns tool registration. Attaching the same [`ToolContext`]
    /// the read and search tools use makes `run` output edit-ready.
    pub fn with_workspace(mut self, workspace: Arc<Mutex<ToolContext>>) -> Self {
        self.workspace = Some(workspace);
        self
    }
}

#[async_trait]
impl Tool for RunTool {
    fn name(&self) -> &str {
        "run"
    }
    fn description(&self) -> &str {
        "Run an approved local developer command from the workspace root. Input: {cmd, timeout_ms?, bg?}. Commands require approval; output is shaped and capped."
    }
    fn schema(&self) -> Value {
        json!({"type":"object","properties":{
            "cmd":{"type":"string","minLength":1},
            "timeout_ms":{"type":"integer","minimum":0,"maximum":240000},
            "bg":{"type":"boolean"}
        },"required":["cmd"],"additionalProperties":false})
    }

    async fn execute(&self, args: Value, ctx: ToolCtx) -> ToolResult {
        let Some(command) = args.get("cmd").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
            return ToolResult::error("run needs a non-empty cmd string");
        };
        let job = command
            .strip_prefix("wait ")
            .and_then(|id| id.trim().parse::<u64>().ok())
            .map(JobId);
        if job.is_none() && !self.approval.approve_call(command, &self.root, &ctx).await {
            return ToolResult::error("command needs user approval before it can run");
        }
        let timeout = args
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .min(MAX_TIMEOUT_MS);
        let background = args.get("bg").and_then(Value::as_bool).unwrap_or(false);
        let started = Instant::now();
        let wait = Duration::from_millis(if background { timeout.min(1_000) } else { timeout });
        let outcome = if let Some(id) = job {
            match self.session.wait(id, Some(wait)) {
                Ok(outcome) => outcome,
                Err(error) => return ToolResult::error(format!("run failed: {error}")),
            }
        } else {
            match self.session.start(command, &self.root, false, Some(wait), None) {
                Ok(outcome) => outcome,
                Err(error) => return ToolResult::error(format!("run failed: {error}")),
            }
        };
        let running_id = if let Outcome::Running { job_id, .. } = &outcome {
            Some(*job_id)
        } else {
            None
        };
        let (status, output, elapsed) = match outcome {
            Outcome::Finished {
                exit_code,
                duration,
                output,
            } => (format!("exit {exit_code}"), output.text(), duration.as_secs_f64()),
            Outcome::Running { job_id, output_so_far } => (
                format!("job {job_id} running"),
                output_so_far.text(),
                started.elapsed().as_secs_f64(),
            ),
        };
        let integrated = match &self.workspace {
            Some(workspace) => match workspace.lock() {
                Ok(mut ctx) => integrate_run_output(Some(&mut ctx), &self.root, command, &output, &status, elapsed),
                Err(_) => integrate_run_output(None, &self.root, command, &output, &status, elapsed),
            },
            None => integrate_run_output(None, &self.root, command, &output, &status, elapsed),
        };
        let seen_added = seen_line_count(&integrated.seen);
        let mut text = integrated.text;
        if let Some(job_id) = running_id {
            text.push_str(&format!("\n[continue with run {{\"cmd\":\"wait {job_id}\"}}]"));
        }
        let mut result = ToolResult::ok(text);
        if self.workspace.is_some() {
            result.ledger.seen_added = Some(seen_added);
        }
        result
    }
}

/// Shape command output and anchor printed compiler source lines when `ctx` is set.
///
/// Location-only references stay unseen. The parent can call this while it already
/// holds the session context, instead of registering a second runner.
pub fn integrate_run_output(
    ctx: Option<&mut ToolContext>,
    root: &Path,
    command: &str,
    output: &str,
    status: &str,
    elapsed: f64,
) -> ToolOutput {
    let shaped = {
        let normalize_root = ctx.as_ref().map(|ctx| ctx.fs.root()).unwrap_or(root);
        shape(
            command,
            &normalize_workspace_paths(normalize_root, output),
            status,
            elapsed,
        )
    };
    match ctx {
        Some(ctx) => anchor_diagnostics(ctx, &shaped),
        None => ToolOutput::ok(shaped, Vec::new()),
    }
}

fn shape(command: &str, output: &str, status: &str, elapsed: f64) -> String {
    let output = mc_shape::pipeline::strip_ansi(output);
    let output = mc_shape::pipeline::normalize_cr(&output);
    let output = mc_shape::pipeline::collapse_duplicates(&output);
    let output = mc_shape::compress::select_compressor(Some(command), &output).compress(&output);
    let output = bound(&output);
    format!("{} · {}\n{}", status, format_elapsed(elapsed), output)
}

fn bound(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() <= DISPLAY_LINES {
        return input.to_owned();
    }
    let omitted = lines.len() - DISPLAY_LINES;
    let mut shown: Vec<String> = lines[..40].iter().map(|line| (*line).to_owned()).collect();
    shown.push(format!("[… {omitted} lines elided; omitted output is not retained …]"));
    shown.extend(lines[lines.len() - 120..].iter().map(|line| (*line).to_owned()));
    shown.join("\n")
}

fn format_elapsed(seconds: f64) -> String {
    if (seconds - seconds.round()).abs() < 1e-9 {
        format!("{}s", seconds.round() as u64)
    } else {
        format!("{seconds:.1}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_bounded_and_transformed() {
        let result = shape("cargo test", "\x1b[31mwarning\x1b[0m\nwarning\n", "exit 0", 1.0);
        assert!(result.starts_with("exit 0 · 1s"));
        assert!(!result.contains('\x1b'));
        let long = (0..250).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let bounded = bound(&long);
        assert!(bounded.contains("lines elided"));
        assert!(bounded.lines().count() <= 201);
    }

    #[test]
    fn run_defaults_to_denied() {
        assert!(!DenyCommands.approve("echo hi", Path::new(".")));
    }

    #[test]
    fn compiler_paths_are_workspace_relative() {
        let output = normalize_workspace_paths(Path::new("C:\\project"), "C:\\project\\src\\lib.rs:4:2: error");
        assert_eq!(output, "src/lib.rs:4:2: error");
        let dotted = normalize_workspace_paths(Path::new("C:\\project"), "./src/lib.rs:4:2: warning");
        assert_eq!(dotted, "src/lib.rs:4:2: warning");
    }
}
