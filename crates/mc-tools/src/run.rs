//! Approved local command execution and bounded output (PLAN.md §7.5).

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mc_agent::{Tool, ToolCtx, ToolResult};
use mc_exec::{JobId, Outcome, Session};
use serde_json::{Value, json};

const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const MAX_TIMEOUT_MS: u64 = 240_000;
const DISPLAY_LINES: usize = 200;

/// Explicit policy hook. An approval UI can implement this; the default denies all commands.
pub trait RunApproval: Send + Sync {
    fn approve(&self, command: &str, cwd: &Path) -> bool;
}

struct DenyCommands;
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
}

impl RunTool {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, mc_exec::Error> {
        Ok(Self {
            root: root.as_ref().to_path_buf(),
            session: Session::new()?,
            approval: Arc::new(DenyCommands),
        })
    }

    pub fn with_approval(mut self, approval: Arc<dyn RunApproval>) -> Self {
        self.approval = approval;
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

    async fn execute(&self, args: Value, _ctx: ToolCtx) -> ToolResult {
        let Some(command) = args.get("cmd").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
            return ToolResult::error("run needs a non-empty cmd string");
        };
        let job = command
            .strip_prefix("wait ")
            .and_then(|id| id.trim().parse::<u64>().ok())
            .map(JobId);
        if job.is_none() && !self.approval.approve(command, &self.root) {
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
        let mut text = shape(
            command,
            &normalize_workspace_paths(&self.root, &output),
            &status,
            elapsed,
        );
        if let Some(job_id) = running_id {
            text.push_str(&format!("\n[continue with run {{\"cmd\":\"wait {job_id}\"}}]"));
        }
        ToolResult::ok(text)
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

/// Replace absolute workspace prefixes in compiler and test output with a relative prefix.
fn normalize_workspace_paths(root: &Path, output: &str) -> String {
    let root = root.to_string_lossy();
    let slash = root.replace('\\', "/");
    let backslash = root.replace('/', "\\");
    output
        .replace(root.as_ref(), ".")
        .replace(&slash, ".")
        .replace(&backslash, ".")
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
        assert_eq!(output, ".\\src\\lib.rs:4:2: error");
    }
}
