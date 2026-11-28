//! The interface concrete tools plug into (`mc-tools` implements it; this crate only schedules).

use async_trait::async_trait;
use mc_core::PathKey;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::event::AgentEvent;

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

/// Outcome of one tool call: the text the model sees plus ledger facts.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub text: String,
    pub is_error: bool,
    pub ledger: LedgerInfo,
}

impl ToolResult {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
            ledger: LedgerInfo::default(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            ledger: LedgerInfo::default(),
        }
    }

    pub fn with_ledger(mut self, ledger: LedgerInfo) -> Self {
        self.ledger = ledger;
        self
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
