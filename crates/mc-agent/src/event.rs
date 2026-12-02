//! Events the loop emits to any front-end (GPUI app, headless JSON, ACP).

use mc_llm::StopReason;
use mc_patch::PatchEvent;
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

/// Decoded patch text kept for one `edit` preview.
///
/// Past this the loop emits one [`PatchEvent::Error`] and drops the parser. The call still receives every
/// argument byte; only the preview is bounded.
pub const PREVIEW_BYTE_CAP: usize = 256 * 1024;

/// Result-token threshold above which a tool row is flagged as expensive for the UI (PLAN.md §12.5).
///
/// This is a display hint only: the result text sent to the model is never changed.
pub const EXPENSIVE_RESULT_TOKENS: u32 = 2_000;

/// A token count attached to a tool call or result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenCount {
    /// Exact count from the active model's tokenizer.
    Known(u32),
    /// No tokenizer is configured for the active model; only a bytes/4 estimate exists in the ledger.
    Unknown,
}

impl TokenCount {
    /// Builds a known count, saturating at `u32::MAX`.
    pub fn known(count: usize) -> Self {
        Self::Known(count.min(u32::MAX as usize) as u32)
    }

    /// The count when a tokenizer was available.
    pub fn value(self) -> Option<u32> {
        match self {
            Self::Known(n) => Some(n),
            Self::Unknown => None,
        }
    }

    pub fn is_known(self) -> bool {
        matches!(self, Self::Known(_))
    }
}

/// Token counts for one tool call, carried on [`AgentEvent::ToolResult`] for the per-tool meter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolTokens {
    /// Tokens in the canonical JSON of the call arguments.
    pub call: TokenCount,
    /// Tokens in the result text as it enters the transcript.
    pub result: TokenCount,
}

impl ToolTokens {
    pub fn new(call: TokenCount, result: TokenCount) -> Self {
        Self { call, result }
    }

    /// True when the result exceeds [`EXPENSIVE_RESULT_TOKENS`]; a UI hint only, never model-visible.
    pub fn is_expensive(&self) -> bool {
        matches!(self.result, TokenCount::Known(n) if n > EXPENSIVE_RESULT_TOKENS)
    }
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
    /// The model request failed transiently and is sent again after `delay_ms` (the retry policy of the provider).
    /// `attempt` counts retries from 1 up to `max_retries`; `reason` is `HTTP 429`, `timeout`, ... without body text.
    /// Purely informational: nothing was added to the transcript.
    Retrying {
        attempt: u32,
        max_retries: u32,
        delay_ms: u64,
        reason: String,
    },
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
    /// One streaming parse event for an `edit` call (PLAN.md §8.6, §12.3).
    ///
    /// Emitted only while that call's arguments stream, including the flush when the call ends. Other tools
    /// do not build a parser. A preview error never fails the call; execution decides.
    ///
    /// [`PatchEvent::SectionStart`] carries the path and the header tag. Looking that tag up in the snapshot
    /// store (current version, stale, unseen) is deferred: this loop does not hold the store.
    PatchPreview {
        id: String,
        event: PatchEvent,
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
        /// Token counts for the call arguments and result; `None` when the producer cannot count them.
        /// Never changes the text sent to the model.
        tokens: Option<ToolTokens>,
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
