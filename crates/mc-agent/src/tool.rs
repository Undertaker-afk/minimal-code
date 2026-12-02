//! The interface concrete tools plug into (`mc-tools` implements it; this crate only schedules).

use std::time::Duration;

use async_trait::async_trait;
use mc_core::PathKey;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::event::AgentEvent;
use crate::transcript::EvidenceHandle;

/// Per-call ledger facts a tool can report (PLAN.md §13.1 `call` / `result` rows).
///
/// Everything is optional; the loop fills `tool`, `turn`, `ok` and (if missing) token counts itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LedgerInfo {
    /// Edit/result format, e.g. `linepatch`.
    pub fmt: Option<String>,
    /// Argument tokens, if the tool measured them (the loop estimates otherwise).
    pub arg_tok: Option<u32>,
    /// Operations in the call.
    pub ops: Option<u32>,
    /// Files touched.
    pub files: Option<u32>,
    /// Recoveries applied by the tool's decoder (e.g. `range_spelling`).
    pub recoveries: Vec<String>,
    /// Result kind, e.g. `ok`, `stale`.
    pub kind: Option<String>,
    /// Anchors remapped through the version chain.
    pub remapped: Option<bool>,
    /// New diagnostics surfaced in the result.
    pub diag_new: Option<u32>,
    /// Lines included in the result.
    pub lines: Option<u32>,
    /// Result was a summary.
    pub summary: Option<bool>,
    /// Result was deduplicated against earlier output.
    pub dedup: Option<bool>,
    /// Seen lines added by this result.
    pub seen_added: Option<u32>,
    /// Result tokens, if measured (the loop estimates otherwise).
    pub result_tok: Option<u32>,
}

/// Typed state of a developer command result, independent of its rendered text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandState {
    /// The process is still running as a background job (see [`CommandResult::job_id`]).
    Running,
    /// The process exited; [`CommandResult::exit_code`] holds its status.
    Exited,
    /// No process was launched: bad input, spawn failure, unknown job.
    LaunchFailed,
    /// The user or policy denied approval; no process was launched.
    Denied,
    /// The run was cancelled before a process exited.
    Cancelled,
}

impl CommandState {
    /// Stable lowercase name for clients that do not want to parse `Debug`.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Exited => "exited",
            Self::LaunchFailed => "launch_failed",
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Typed facts about a command result, carried alongside the rendered text.
///
/// Renderers can bind these fields directly instead of parsing the `exit N · Xs`
/// header. Launch failures and cancellation are separate from an exit status:
/// only [`CommandState::Exited`] ever carries an `exit_code`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandResult {
    pub state: CommandState,
    /// Process exit status. `Some` only when `state` is [`CommandState::Exited`].
    pub exit_code: Option<i32>,
    /// Wall time covered by this result, from the moment the call started.
    pub duration: Duration,
    /// Command output was elided while capturing or shaping.
    pub truncated: bool,
    /// Background job to continue, present only while [`CommandState::Running`].
    pub job_id: Option<u64>,
    /// Exact command line that ran, or the line the user was asked to approve.
    pub executed: Option<String>,
}

impl CommandResult {
    pub fn exited(exit_code: i32, duration: Duration, truncated: bool) -> Self {
        Self {
            state: CommandState::Exited,
            exit_code: Some(exit_code),
            duration,
            truncated,
            job_id: None,
            executed: None,
        }
    }

    pub fn running(job_id: u64, duration: Duration, truncated: bool) -> Self {
        Self {
            state: CommandState::Running,
            exit_code: None,
            duration,
            truncated,
            job_id: Some(job_id),
            executed: None,
        }
    }

    pub fn launch_failed(duration: Duration) -> Self {
        Self {
            state: CommandState::LaunchFailed,
            exit_code: None,
            duration,
            truncated: false,
            job_id: None,
            executed: None,
        }
    }

    pub fn denied(duration: Duration) -> Self {
        Self {
            state: CommandState::Denied,
            exit_code: None,
            duration,
            truncated: false,
            job_id: None,
            executed: None,
        }
    }

    pub fn cancelled(duration: Duration) -> Self {
        Self {
            state: CommandState::Cancelled,
            exit_code: None,
            duration,
            truncated: false,
            job_id: None,
            executed: None,
        }
    }

    /// Record the exact command line this result refers to.
    pub fn with_executed(mut self, command: impl Into<String>) -> Self {
        self.executed = Some(command.into());
        self
    }

    /// Milliseconds, saturated for clients that use integer durations.
    pub fn duration_ms(&self) -> u64 {
        u64::try_from(self.duration.as_millis()).unwrap_or(u64::MAX)
    }

    /// True only for a clean exit with status 0.
    pub fn succeeded(&self) -> bool {
        self.state == CommandState::Exited && self.exit_code == Some(0)
    }
}

/// Outcome of one tool call: the text the model sees plus ledger facts.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub text: String,
    pub is_error: bool,
    pub ledger: LedgerInfo,
    /// Typed command facts, `None` for non-command tools and synthesized results.
    pub command: Option<CommandResult>,
    /// One-line note the loop appends as a transcript system entry after this result.
    pub system_note: Option<String>,
    /// File-version evidence handles seen or produced by this call.
    pub evidence: Vec<EvidenceHandle>,
    /// `true` when the tool explicitly reported its file evidence (even if empty).
    pub evidence_tracked: bool,
}

impl ToolResult {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
            ledger: LedgerInfo::default(),
            command: None,
            system_note: None,
            evidence: Vec::new(),
            evidence_tracked: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            ledger: LedgerInfo::default(),
            command: None,
            system_note: None,
            evidence: Vec::new(),
            evidence_tracked: false,
        }
    }

    pub fn with_ledger(mut self, ledger: LedgerInfo) -> Self {
        self.ledger = ledger;
        self
    }

    /// Attach typed command facts without changing the rendered text.
    pub fn with_command(mut self, command: CommandResult) -> Self {
        self.command = Some(command);
        self
    }

    /// Attach the one-line system note the model should see after this result.
    pub fn with_system_note(mut self, note: impl Into<String>) -> Self {
        self.system_note = Some(note.into());
        self
    }

    /// Attach file-version evidence handles produced or seen by this tool call.
    pub fn with_evidence(mut self, evidence: Vec<EvidenceHandle>) -> Self {
        self.evidence = evidence;
        self.evidence_tracked = true;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exited_results_carry_an_exit_code() {
        let exited = CommandResult::exited(7, Duration::from_millis(1500), true);
        assert_eq!(exited.state, CommandState::Exited);
        assert_eq!(exited.exit_code, Some(7));
        assert!(exited.truncated);
        assert_eq!(exited.duration_ms(), 1500);
        assert!(!exited.succeeded());
        assert_eq!(CommandState::Exited.label(), "exited");

        for other in [
            CommandResult::running(3, Duration::from_secs(1), false),
            CommandResult::launch_failed(Duration::ZERO),
            CommandResult::denied(Duration::ZERO),
            CommandResult::cancelled(Duration::ZERO),
        ] {
            assert_eq!(other.exit_code, None);
            assert!(!other.succeeded());
        }
        assert_eq!(CommandState::LaunchFailed.label(), "launch_failed");
        assert_eq!(CommandState::Denied.label(), "denied");
        assert_eq!(CommandState::Cancelled.label(), "cancelled");
    }

    #[test]
    fn command_metadata_is_optional_and_does_not_change_text() {
        let result =
            ToolResult::ok("exit 0 · 1s\nok").with_command(CommandResult::exited(0, Duration::from_secs(1), false));
        assert_eq!(result.text, "exit 0 · 1s\nok");
        assert!(result.command.as_ref().is_some_and(CommandResult::succeeded));
        assert_eq!(ToolResult::error("nope").command, None);
    }
}

/// Which files a call may write; drives the scheduler.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WritePaths {
    /// No writes declared.
    #[default]
    None,
    /// Writes exactly these paths: serialized against other calls touching them.
    Paths(Vec<PathKey>),
    /// May touch anything (shell `run`): serialized against every other call.
    Global,
}

/// Scheduling class of one concrete call (see [`classify`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Read-only: runs concurrently with other reads.
    Read,
    /// Writes these paths.
    Write(Vec<PathKey>),
    /// Runs alone, in order, relative to every other call in the message.
    Exclusive,
}

/// Runtime context handed to [`Tool::execute`].
#[derive(Clone, Debug)]
pub struct ToolCtx {
    /// Provider-assigned call id.
    pub call_id: String,
    /// Request number this call belongs to (1-based; matches the ledger `turn`).
    pub turn: u32,
    /// Fired when the user interrupts. The execute future is also dropped right away, so tools must be
    /// cancel-safe (apply edits atomically; use `kill_on_drop` for child processes).
    pub cancel: CancellationToken,
    events: Option<UnboundedSender<AgentEvent>>,
}

impl ToolCtx {
    pub(crate) fn new(
        call_id: String,
        turn: u32,
        cancel: CancellationToken,
        events: Option<UnboundedSender<AgentEvent>>,
    ) -> Self {
        Self {
            call_id,
            turn,
            cancel,
            events,
        }
    }

    /// A context not attached to a running agent (for unit-testing tools).
    pub fn detached(call_id: impl Into<String>) -> Self {
        Self::new(call_id.into(), 0, CancellationToken::new(), None)
    }

    /// Streams partial output to the UI (never reaches the model).
    pub fn progress(&self, text: impl Into<String>) {
        if let Some(tx) = &self.events {
            let _ = tx.send(AgentEvent::ToolProgress {
                id: self.call_id.clone(),
                text: text.into(),
            });
        }
    }
}

/// A tool the model can call.
///
/// `name`, `description`, `schema` and `grammar` are frozen into the cached prompt prefix at session start, so
/// they MUST be pure functions of the tool's configuration (no timestamps, no ordering that varies per run).
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    /// JSON schema of the arguments object.
    fn schema(&self) -> Value;
    /// Responses-API custom-tool grammar (Lark), if the tool is freeform.
    fn grammar(&self) -> Option<String> {
        None
    }
    /// `true` when the tool never writes anything (safe to run concurrently with other reads).
    fn parallel_safe(&self) -> bool {
        false
    }
    /// Paths this specific call writes. Takes precedence over [`Tool::parallel_safe`] when not `None`.
    fn write_paths(&self, _args: &Value) -> WritePaths {
        WritePaths::None
    }
    async fn execute(&self, args: Value, ctx: ToolCtx) -> ToolResult;
}

/// Scheduling class of `tool` called with `args`.
///
/// Declared writes win; otherwise `parallel_safe` means read-only; a tool that is neither is `Exclusive`.
pub fn classify(tool: &dyn Tool, args: &Value) -> Effect {
    match tool.write_paths(args) {
        WritePaths::Paths(p) if !p.is_empty() => Effect::Write(p),
        WritePaths::Global => Effect::Exclusive,
        _ if tool.parallel_safe() => Effect::Read,
        _ => Effect::Exclusive,
    }
}
