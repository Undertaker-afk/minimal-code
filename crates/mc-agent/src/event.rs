//! Events the loop emits to any front-end (GPUI app, headless JSON, ACP).

use mc_llm::StopReason;
use mc_tokens::Usage;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

use crate::budget::BudgetKind;
use crate::tool::CommandResult;

/// Where the loop sends events. Unbounded so a slow UI can never stall the model stream; a dropped receiver is
/// ignored.
pub type EventSink = UnboundedSender<AgentEvent>;

/// Who produced a tool result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultOrigin {
    /// The tool ran.
    Tool,
    /// A runaway guard answered instead of running the call (duplicate / over the cap).
    Guard,
    /// Synthesized because the user interrupted.
    Interrupted,
    /// Never ran: invalid arguments, unknown tool, truncated or refused response.
    Rejected,
}

/// Why a mid-run user message entered the transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectKind {
    /// Steer: delivered right after the current tool results.
    Steer,
    /// Queue: delivered after the current task finished.
    Queued,
}

/// Why `run` returned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    /// The model finished without further tool calls.
    Done,
    /// The user cancelled.
    Interrupted,
    /// A hard budget cap was reached.
    Budget(BudgetKind),
    /// The model refused.
    Refused,
    /// The response hit the output limit (tool calls in it were not run).
    Truncated,
    /// A guard needs the user (e.g. the same call failed 5×).
    NeedsUser(String),
    /// Provider/stream failure or unrecoverable guard trip.
    Error(String),
}

/// Totals for one `run` call.
#[derive(Clone, Debug, PartialEq)]
pub struct RunSummary {
    pub reason: FinishReason,
    /// Requests issued during this session so far.
    pub turns: u32,
    /// Session usage totals.
    pub usage: Usage,
    /// Session cost in USD (0 when the model has no price).
    pub usd: f64,
    /// Steer/queue messages that were never delivered (restore them to the composer).
    pub undelivered: Vec<String>,
}

/// One event of the stream a front-end renders.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    TextDelta(String),
    Thinking,
    ReasoningSummaryDelta(String),
    /// A tool call began streaming from the model.
    ToolStarted {
        id: String,
        name: String,
    },
    /// Raw argument JSON fragment (for live edit previews).
    ToolArgsDelta {
        id: String,
        delta: String,
    },
    /// Execution of the call started (dependencies settled).
    ToolRunning {
        id: String,
        name: String,
    },
    /// Partial tool output for the UI only.
    ToolProgress {
        id: String,
        text: String,
    },
    /// Final result text exactly as it enters the transcript.
    ToolResult {
        id: String,
        name: String,
        text: String,
        is_error: bool,
        origin: ResultOrigin,
        /// Typed facts for developer command tools; `None` for other tools and guarded results.
        command: Option<CommandResult>,
    },
    /// Provider usage for one request.
    Usage {
        turn: u32,
        usage: Usage,
        usd: Option<f64>,
    },
    /// One request/response/tool-execution cycle finished.
    TurnDone {
        turn: u32,
        stop: Option<StopReason>,
    },
    /// A steer/queued user message entered the transcript.
    UserMessage {
        text: String,
        kind: InjectKind,
    },
    /// A runaway guard intervened.
    Guard {
        kind: String,
        detail: String,
    },
    /// A budget crossed its warning fraction.
    BudgetWarning {
        kind: BudgetKind,
        used: f64,
        limit: f64,
    },
    /// A failure worth showing.
    Error {
        message: String,
    },
    /// `run` is returning.
    Finished(RunSummary),
}
