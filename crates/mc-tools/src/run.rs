//! Approved local command execution and bounded output (PLAN.md §7.5).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mc_agent::{CommandResult, Tool, ToolCtx, ToolResult};
use mc_exec::{JobId, Outcome, SandboxLaunch, Session};
use mc_sandbox::{LaunchContext, SandboxBackend};
use serde_json::{Value, json};

use crate::diagnostics::{anchor_diagnostics, normalize_workspace_paths, seen_line_count};
use crate::{ToolContext, ToolOutput};

const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const MAX_TIMEOUT_MS: u64 = 240_000;
const DISPLAY_LINES: usize = 200;

/// What an approval policy decided for one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunResolution {
    /// Run `command` exactly. `note` is a one-line system note when the user changed the command.
    Allow {
        /// Exact text to execute.
        command: String,
        /// Compact note for the model. `None` when the command was not edited.
        note: Option<String>,
    },
    /// Do not run anything.
    Deny,
}

/// Explicit policy hook. An approval UI can implement this; the default denies all commands.
#[async_trait]
pub trait RunApproval: Send + Sync {
    fn approve(&self, command: &str, cwd: &Path) -> bool;

    /// Per-call form the tool actually awaits; an interactive host overrides it to wait for the user. Must resolve
    /// (deny) when `call.cancel` fires. Defaults to the synchronous [`approve`](Self::approve).
    async fn approve_call(&self, command: &str, cwd: &Path, _call: &ToolCtx) -> bool {
        self.approve(command, cwd)
    }

    /// Like [`approve_call`](Self::approve_call), but may substitute an edited command line.
    ///
    /// The default allows the original command unchanged when [`approve_call`](Self::approve_call) is true.
    async fn resolve(&self, command: &str, cwd: &Path, call: &ToolCtx) -> RunResolution {
        if self.approve_call(command, cwd, call).await {
            RunResolution::Allow {
                command: command.to_owned(),
                note: None,
            }
        } else {
            RunResolution::Deny
        }
    }

    /// Like [`resolve`](Self::resolve), with optional model supplied approval context.
    async fn resolve_with_reason(
        &self,
        command: &str,
        cwd: &Path,
        call: &ToolCtx,
        _why: Option<&str>,
    ) -> RunResolution {
        self.resolve(command, cwd, call).await
    }

    /// Identifier of the agent run this approval belongs to, when it has one. A sandboxed command's answers about
    /// network hosts are remembered per run, and the question names it.
    fn run_scope(&self) -> Option<u64> {
        None
    }
}

/// Decides, for each command, whether `run` executes inside an OS sandbox (PLAN.md §19.3).
pub trait RunSandbox: Send + Sync {
    /// `Ok(Some(backend))`: run the command inside it. `Ok(None)`: sandboxed mode is off; run as before.
    /// `Err(reason)`: sandboxed mode is on but the sandbox cannot start. The command must fail with that reason and
    /// must **not** run unsandboxed.
    fn backend(&self) -> Result<Option<Arc<dyn SandboxBackend>>, String>;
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
    /// Where commands run. `None` always runs them unsandboxed, as the CLI and TUI do.
    sandbox: Option<Arc<dyn RunSandbox>>,
    /// The one-time note about the sandbox shell has been sent.
    sandbox_noted: AtomicBool,
}

impl RunTool {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, mc_exec::Error> {
        Ok(Self {
            root: root.as_ref().to_path_buf(),
            session: Session::new()?,
            approval: Arc::new(DenyCommands),
            workspace: None,
            sandbox: None,
            sandbox_noted: AtomicBool::new(false),
        })
    }

    pub fn with_approval(mut self, approval: Arc<dyn RunApproval>) -> Self {
        self.approval = approval;
        self
    }

    /// Run commands where `sandbox` says: inside the OS sandbox while sandboxed mode is on.
    pub fn with_sandbox(mut self, sandbox: Arc<dyn RunSandbox>) -> Self {
        self.sandbox = Some(sandbox);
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
        "Run a local developer command. Input: {cmd, why?, timeout_ms?, bg?}. Commands need approval; output is capped."
    }
    fn schema(&self) -> Value {
        json!({"type":"object","properties":{
            "cmd":{"type":"string","minLength":1},
            "timeout_ms":{"type":"integer","minimum":0,"maximum":240000},
            "bg":{"type":"boolean"},
            "why":{"type":"string"}
        },"required":["cmd"],"additionalProperties":false})
    }

    async fn execute(&self, args: Value, ctx: ToolCtx) -> ToolResult {
        let started = Instant::now();
        if ctx.cancel.is_cancelled() {
            return ToolResult::error("run cancelled before it started")
                .with_command(CommandResult::cancelled(started.elapsed()));
        }
        let Some(command) = args.get("cmd").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
            return ToolResult::error("run needs a non-empty cmd string")
                .with_command(CommandResult::launch_failed(started.elapsed()));
        };
        let job = command
            .strip_prefix("wait ")
            .and_then(|id| id.trim().parse::<u64>().ok())
            .map(JobId);
        let (command, edit_note) = if job.is_none() {
            let why = args
                .get("why")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match self.approval.resolve_with_reason(command, &self.root, &ctx, why).await {
                RunResolution::Deny => {
                    return ToolResult::error("command needs user approval before it can run")
                        .with_command(CommandResult::denied(started.elapsed()).with_executed(command));
                }
                RunResolution::Allow { command, note } => (command, note),
            }
        } else {
            (command.to_owned(), None)
        };
        let timeout = args
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .min(MAX_TIMEOUT_MS);
        let background = args.get("bg").and_then(Value::as_bool).unwrap_or(false);
        let wait = Duration::from_millis(if background { timeout.min(1_000) } else { timeout });
        let mut sandbox_note = None;
        let outcome = if let Some(id) = job {
            match self.session.wait(id, Some(wait)) {
                Ok(outcome) => outcome,
                Err(error) => {
                    return ToolResult::error(format!("run failed: {error}"))
                        .with_command(CommandResult::launch_failed(started.elapsed()));
                }
            }
        } else {
            let backend = match self.sandbox.as_ref().map(|sandbox| sandbox.backend()).transpose() {
                Ok(backend) => backend.flatten(),
                Err(reason) => {
                    // Sandboxed mode is on and the sandbox did not start: fail, never fall back.
                    return ToolResult::error(format!("run failed: {reason}"))
                        .with_command(CommandResult::launch_failed(started.elapsed()));
                }
            };
            let started_in = match &backend {
                Some(backend) => self.session.start_sandboxed(
                    &command,
                    &self.root,
                    Some(wait),
                    None,
                    SandboxLaunch {
                        backend: backend.as_ref(),
                        context: LaunchContext {
                            command: command.clone(),
                            call_id: Some(ctx.call_id.clone()),
                            scope: self.approval.run_scope(),
                        },
                    },
                ),
                None => self.session.start(&command, &self.root, false, Some(wait), None),
            };
            match started_in {
                Ok(outcome) => {
                    if backend.is_some() && !self.sandbox_noted.swap(true, Ordering::Relaxed) {
                        sandbox_note = Some(sandbox_disclosure(&self.session));
                    }
                    outcome
                }
                Err(error) => {
                    return ToolResult::error(format!("run failed: {error}"))
                        .with_command(CommandResult::launch_failed(started.elapsed()));
                }
            }
        };
        let running_id = if let Outcome::Running { job_id, .. } = &outcome {
            Some(*job_id)
        } else {
            None
        };
        let mut meta = match &outcome {
            Outcome::Finished {
                exit_code, duration, ..
            } => CommandResult::exited(*exit_code, *duration, false),
            Outcome::Running { job_id, .. } => CommandResult::running(job_id.0, started.elapsed(), false),
        };
        if ctx.cancel.is_cancelled() {
            meta = CommandResult::cancelled(started.elapsed());
        }
        meta = meta.with_executed(command.clone());
        let (status, output) = match outcome {
            Outcome::Finished { exit_code, output, .. } => (format!("exit {exit_code}"), output.text()),
            Outcome::Running { job_id, output_so_far } => (format!("job {job_id} running"), output_so_far.text()),
        };
        // The rendered header keeps using the same duration as before: the process
        // duration for a finished job, the observed wall time otherwise.
        let elapsed = meta.duration.as_secs_f64();
        let (integrated, truncated) = match &self.workspace {
            Some(workspace) => match workspace.lock() {
                Ok(mut ctx) => {
                    integrate_run_output_meta(Some(&mut ctx), &self.root, &command, &output, &status, elapsed)
                }
                Err(_) => integrate_run_output_meta(None, &self.root, &command, &output, &status, elapsed),
            },
            None => integrate_run_output_meta(None, &self.root, &command, &output, &status, elapsed),
        };
        meta.truncated = truncated;
        let seen_added = seen_line_count(&integrated.seen);
        let mut text = integrated.text;
        if let Some(job_id) = running_id {
            text.push_str(&format!("\n[continue with run {{\"cmd\":\"wait {job_id}\"}}]"));
        }
        let mut result = ToolResult::ok(text).with_command(meta);
        if let Some(note) = edit_note {
            result = result.with_system_note(note);
        }
        if let Some(note) = sandbox_note {
            result = result.with_system_note(note);
        }
        if self.workspace.is_some() {
            result.ledger.seen_added = Some(seen_added);
        }
        result
    }
}

/// One line, sent once, telling the model what a sandboxed command can and cannot do.
fn sandbox_disclosure(session: &Session) -> String {
    format!(
        "Commands now run in the OS sandbox ({}): the workspace is writable, the network goes through an allowlist \
         proxy (HTTP(S)_PROXY is set; unknown hosts ask the user), and nothing else is reachable.",
        session.sandbox_shell().summary()
    )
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
    integrate_run_output_meta(ctx, root, command, output, status, elapsed).0
}

/// Same rendering as [`integrate_run_output`], plus whether output was elided.
///
/// The rendered text is byte-for-byte the same; callers that only need text can
/// keep using [`integrate_run_output`].
pub fn integrate_run_output_meta(
    ctx: Option<&mut ToolContext>,
    root: &Path,
    command: &str,
    output: &str,
    status: &str,
    elapsed: f64,
) -> (ToolOutput, bool) {
    let (shaped, truncated) = {
        let normalize_root = ctx.as_ref().map(|ctx| ctx.fs.root()).unwrap_or(root);
        shape_with_truncation(
            command,
            &normalize_workspace_paths(normalize_root, output),
            status,
            elapsed,
        )
    };
    let out = match ctx {
        Some(ctx) => anchor_diagnostics(ctx, &shaped),
        None => ToolOutput::ok(shaped, Vec::new()),
    };
    (out, truncated)
}

#[cfg(test)]
fn shape(command: &str, output: &str, status: &str, elapsed: f64) -> String {
    shape_with_truncation(command, output, status, elapsed).0
}

fn shape_with_truncation(command: &str, output: &str, status: &str, elapsed: f64) -> (String, bool) {
    let output = mc_shape::pipeline::strip_ansi(output);
    let output = mc_shape::pipeline::normalize_cr(&output);
    let output = mc_shape::pipeline::collapse_duplicates(&output);
    // Command compressors can drop lines before `bound` sees them (cargo
    // progress, passing test rows), so compare counts too.
    let before = output.lines().count();
    let output = mc_shape::compress::select_compressor(Some(command), &output).compress(&output);
    let (output, bound_truncated) = bound_with_flag(&output);
    let truncated = bound_truncated || output.lines().count() < before;
    (
        format!("{} · {}\n{}", status, format_elapsed(elapsed), output),
        truncated,
    )
}

#[cfg(test)]
fn bound(input: &str) -> String {
    bound_with_flag(input).0
}

/// Keep the first 40 and last 120 lines of an over-long output; report that it was elided.
fn bound_with_flag(input: &str) -> (String, bool) {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() <= DISPLAY_LINES {
        return (input.to_owned(), false);
    }
    let omitted = lines.len() - DISPLAY_LINES;
    let mut shown: Vec<String> = lines[..40].iter().map(|line| (*line).to_owned()).collect();
    shown.push(format!("[… {omitted} lines elided; omitted output is not retained …]"));
    shown.extend(lines[lines.len() - 120..].iter().map(|line| (*line).to_owned()));
    (shown.join("\n"), true)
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
    use mc_agent::CommandState;
    use serde_json::json;

    struct AllowAll;
    impl RunApproval for AllowAll {
        fn approve(&self, _command: &str, _cwd: &Path) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn run_tool_reports_typed_exit_code_and_duration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = RunTool::new(dir.path())
            .expect("session")
            .with_approval(Arc::new(AllowAll));
        let result = tool
            .execute(json!({"cmd":"exit 7", "timeout_ms":60000}), ToolCtx::detached("c1"))
            .await;
        let meta = result.command.expect("command metadata");
        assert_eq!(meta.state, CommandState::Exited);
        assert_eq!(meta.exit_code, Some(7));
        assert!(!meta.truncated);
        assert_eq!(meta.job_id, None);
        assert!(result.text.starts_with("exit 7 · "));
    }

    #[tokio::test]
    async fn run_tool_keeps_echo_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = RunTool::new(dir.path())
            .expect("session")
            .with_approval(Arc::new(AllowAll));
        let result = tool
            .execute(
                json!({"cmd":"echo scripted-ok", "timeout_ms":60000}),
                ToolCtx::detached("c1"),
            )
            .await;
        assert!(result.text.contains("scripted-ok"), "{}", result.text);
    }

    #[tokio::test]
    async fn denial_and_unknown_job_are_not_exit_codes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let denied = RunTool::new(dir.path())
            .expect("session")
            .execute(json!({"cmd":"echo hi"}), ToolCtx::detached("c2"))
            .await;
        assert!(denied.is_error);
        let meta = denied.command.expect("command metadata");
        assert_eq!(meta.state, CommandState::Denied);
        assert_eq!(meta.exit_code, None);

        let unknown = RunTool::new(dir.path())
            .expect("session")
            .execute(json!({"cmd":"wait 999"}), ToolCtx::detached("c3"))
            .await;
        assert!(unknown.is_error);
        let meta = unknown.command.expect("command metadata");
        assert_eq!(meta.state, CommandState::LaunchFailed);
        assert_eq!(meta.exit_code, None);
    }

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
    fn truncation_flag_matches_elision_without_changing_rendered_text() {
        // An unknown command uses the identity compressor, so only `bound` can elide.
        let short = "one\ntwo\n";
        let (rendered, truncated) = shape_with_truncation("echo hi", short, "exit 0", 1.0);
        assert_eq!(rendered, shape("echo hi", short, "exit 0", 1.0));
        assert!(!truncated);

        let long = (0..250).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let (rendered, truncated) = shape_with_truncation("echo hi", &long, "exit 1", 2.5);
        assert_eq!(rendered, shape("echo hi", &long, "exit 1", 2.5));
        assert!(truncated);
        assert!(rendered.starts_with("exit 1 · 2.5s\n"));
        assert!(rendered.contains("lines elided"));
    }

    #[test]
    fn command_compressor_elision_is_reported_as_truncated() {
        // cargo's compressor drops progress rows; that is shortened output too.
        let noisy = (0..250)
            .map(|n| format!("Compiling crate {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (rendered, truncated) = shape_with_truncation("cargo build", &noisy, "exit 0", 1.0);
        assert_eq!(rendered, shape("cargo build", &noisy, "exit 0", 1.0));
        assert!(truncated);
    }

    #[test]
    fn integrate_reports_truncation_to_the_caller() {
        let long = (0..250).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let (output, truncated) = integrate_run_output_meta(None, Path::new("."), "echo hi", &long, "exit 0", 1.0);
        assert!(truncated);
        assert!(output.text.starts_with("exit 0 · 1s\n"));

        let (output, truncated) =
            integrate_run_output_meta(None, Path::new("."), "echo hi", "all good\n", "exit 0", 1.0);
        assert!(!truncated);
        assert_eq!(output.text, "exit 0 · 1s\nall good\n");
    }

    /// Where a test says commands run.
    struct Where(Result<Option<Arc<dyn SandboxBackend>>, String>);
    impl RunSandbox for Where {
        fn backend(&self) -> Result<Option<Arc<dyn SandboxBackend>>, String> {
            self.0.clone()
        }
    }

    /// A sandbox that records the launch it is asked for and refuses it.
    #[derive(Debug, Default)]
    struct Recording {
        seen: Mutex<Vec<mc_sandbox::LaunchContext>>,
        scratch: std::path::PathBuf,
    }
    impl SandboxBackend for Recording {
        fn name(&self) -> &'static str {
            "recording"
        }
        fn guarantee(&self) -> mc_sandbox::Guarantee {
            mc_sandbox::Guarantee::Jailed
        }
        fn scratch_dir(&self) -> &Path {
            &self.scratch
        }
        fn spawn(
            &self,
            request: mc_sandbox::LaunchRequest<'_>,
        ) -> Result<Box<dyn mc_sandbox::SandboxChild>, mc_sandbox::SandboxError> {
            self.seen.lock().unwrap().push(request.context);
            Err(mc_sandbox::SandboxError::Launch("recorded, not run".into()))
        }
    }

    struct Scoped;
    impl RunApproval for Scoped {
        fn approve(&self, _command: &str, _cwd: &Path) -> bool {
            true
        }
        fn run_scope(&self) -> Option<u64> {
            Some(5)
        }
    }

    #[tokio::test]
    async fn sandboxed_mode_that_cannot_start_fails_the_command_and_does_not_run_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("ran.txt");
        let tool = RunTool::new(dir.path())
            .expect("session")
            .with_approval(Arc::new(AllowAll))
            .with_sandbox(Arc::new(Where(Err(
                "the sandbox is not available (no kernel support)".into()
            ))));
        let result = tool
            .execute(
                json!({"cmd":"echo ran > ran.txt", "timeout_ms":60000}),
                ToolCtx::detached("c1"),
            )
            .await;
        assert!(result.is_error, "{}", result.text);
        assert!(result.text.contains("no kernel support"), "{}", result.text);
        let meta = result.command.expect("command metadata");
        assert_eq!(meta.state, CommandState::LaunchFailed);
        assert!(!marker.exists(), "nothing may fall back to running unsandboxed");
    }

    #[tokio::test]
    async fn sandbox_off_runs_the_command_as_before() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = RunTool::new(dir.path())
            .expect("session")
            .with_approval(Arc::new(AllowAll))
            .with_sandbox(Arc::new(Where(Ok(None))));
        let result = tool
            .execute(
                json!({"cmd":"echo plain-run", "timeout_ms":60000}),
                ToolCtx::detached("c1"),
            )
            .await;
        assert!(!result.is_error && result.text.contains("plain-run"), "{}", result.text);
        assert!(
            !result.text.contains("sandbox"),
            "no sandbox note when it is off: {}",
            result.text
        );
    }

    #[tokio::test]
    async fn a_sandboxed_command_reaches_the_backend_with_its_run_call_and_text() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backend = Arc::new(Recording {
            scratch: dir.path().join("scripts"),
            ..Recording::default()
        });
        let tool = RunTool::new(dir.path())
            .expect("session")
            .with_approval(Arc::new(Scoped))
            .with_sandbox(Arc::new(Where(Ok(Some(backend.clone() as Arc<dyn SandboxBackend>)))));
        let result = tool
            .execute(
                json!({"cmd":"echo from-the-model", "timeout_ms":60000}),
                ToolCtx::detached("call-9"),
            )
            .await;
        assert!(result.is_error);
        assert!(result.text.contains("recorded, not run"), "{}", result.text);
        let seen = backend.seen.lock().unwrap();
        assert_eq!(
            *seen,
            vec![mc_sandbox::LaunchContext {
                command: "echo from-the-model".into(),
                call_id: Some("call-9".into()),
                scope: Some(5),
            }]
        );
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
