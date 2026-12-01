//! UI-agnostic agent loop core (PLAN.md §9).
//!
//! * [`Tool`] / [`ToolRegistry`]: the interface `mc-tools` implements; definitions are byte-stable.
//! * [`Agent`]: request → stream → guard → schedule → append results, with steering ([`AgentHandle`]), hard
//!   [`Budget`]s and a token ledger.
//! * [`scheduler`]: reads concurrent, writes serialized per path, reads wait for earlier writes.
//! * [`guard`]: duplicate/cap/repeat guards and the streaming repetition watchdog.
//! * [`testing`]: a scripted provider for tests without a network.

pub mod agent;
pub mod budget;
pub mod compaction;
pub mod control;
pub mod event;
pub mod guard;
pub mod ledger;
pub mod prompt;
pub mod registry;
pub mod scheduler;
pub mod testing;
pub mod tool;
pub mod transcript;

pub use agent::{Agent, AgentConfig, AgentError, RestoredTotals, WRITE_DENIED};
pub use budget::{Budget, BudgetKind, BudgetState};
pub use compaction::{
    CompactionConfig, CompactionOutcome, InvalidationOutcome, SeenInvalidator, plan_compaction_range,
};
pub use control::AgentHandle;
pub use event::{
    AgentEvent, EXPENSIVE_RESULT_TOKENS, EventSink, FinishReason, InjectKind, PREVIEW_BYTE_CAP, ResultOrigin,
    RunSummary, TokenCount, ToolTokens,
};
pub use guard::{
    MAX_CALLS_PER_MESSAGE, RepeatGuard, RepetitionConfig, RepetitionWatchdog, StreamKind, StreamWatchdog,
    WatchdogFactory,
};
pub use ledger::{FileLedger, LedgerSink, MemoryLedger, NullLedger};
pub use mc_patch::{PatchEvent, TagRef};
pub use prompt::{PromptParts, PromptVariant, build_system_prompt};
pub use registry::{DefinitionOptions, RegistryError, ToolRegistry, canonical, canonical_string};
pub use tool::{CommandResult, CommandState, Effect, LedgerInfo, Tool, ToolCtx, ToolResult, WritePaths, classify};
pub use transcript::{
    AssistantBlock, CallRecord, CallResult, CompactionRecord, Entry, EvidenceHandle, Transcript, WireFormat,
};
