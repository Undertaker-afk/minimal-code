//! The agent loop (PLAN.md §9.1): request → stream → guard → schedule → append results → repeat.

use std::{collections::HashMap, fmt, sync::Arc, time::Instant};

use futures_util::StreamExt;
use mc_llm::{CacheBreakpoint, CacheScope, ContentBlock, Event, OpaqueBlock, Provider, Request, StopReason};
use mc_patch::{JsonPatchStream, ParseError, ParseErrorKind, PatchEvent, Span};
use mc_tokens::{LedgerEvent, ModelPrice, ModelRegistry, Tokenizer, Usage};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    budget::{Budget, BudgetState},
    compaction::{
        self, CompactionConfig, CompactionOutcome, InvalidationOutcome, SeenInvalidator, TrackedEntryEvidence,
    },
    control::{AgentHandle, Control},
    event::{
        AgentEvent, EventSink, FinishReason, InjectKind, PREVIEW_BYTE_CAP, ResultOrigin, RunSummary, TokenCount,
        ToolTokens,
    },
    guard::{
        self, Disposition, MAX_CALLS_PER_MESSAGE, ParsedCall, RepeatGuard, RepeatVerdict, RepetitionConfig,
        RepetitionWatchdog, StreamKind, WatchdogFactory, loop_hint,
    },
    ledger::LedgerSink,
    prompt::{PromptParts, PromptVariant, build_system_prompt},
    registry::{ToolRegistry, canonical_string},
    scheduler::{self, Job, Outcome},
    tool::{ToolResult, classify},
    transcript::{AssistantBlock, CallRecord, CallResult, Entry, Transcript, WireFormat},
};

/// Everything configurable about one session.
#[derive(Clone)]
pub struct AgentConfig {
    pub model: String,
    /// The frozen system prompt (see [`crate::build_system_prompt`]).
    pub system_prompt: String,
    /// `max_tokens` per request.
    pub max_tokens: u32,
    pub effort: Option<String>,
    pub prompt_cache_key: Option<String>,
    pub wire: WireFormat,
    pub budget: Budget,
    /// Per-MTok prices; required when `budget.max_usd` is set.
    pub price: Option<ModelPrice>,
    /// Calls beyond this in one assistant message are skipped (§9.4b).
    pub max_calls_per_message: usize,
    /// Identical failing call: stop hint at this count / pause the agent at `repeat_pause_at` (§9.4c).
    pub repeat_hint_at: u32,
    pub repeat_pause_at: u32,
    /// Streaming repetition watchdog (§9.4d). `None` disables it.
    pub watchdog: Option<WatchdogFactory>,
    /// Aborted-by-watchdog responses tolerated in one run before giving up.
    pub max_watchdog_retries: u32,
    /// Truncated (`max_tokens`) responses with tool calls tolerated in one run before giving up.
    pub max_truncation_retries: u32,
    /// Put a cache breakpoint on the last message (the growing tail).
    pub cache_tail: bool,
    /// Token counter for ledger estimates; `None` = bytes / 4.
    pub tokenizer: Option<Arc<dyn Tokenizer>>,
    /// Id of the ledger `task` row written when a run finishes.
    pub task_id: String,
    /// Context compaction policy (PLAN.md §11, §28.7).
    pub compaction: CompactionConfig,
}

impl AgentConfig {
    pub fn new(model: impl Into<String>, system_prompt: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            system_prompt: system_prompt.into(),
            max_tokens: 16_384,
            effort: None,
            prompt_cache_key: None,
            wire: WireFormat::default(),
            budget: Budget::default(),
            price: None,
            max_calls_per_message: MAX_CALLS_PER_MESSAGE,
            repeat_hint_at: 3,
            repeat_pause_at: 5,
            watchdog: Some(RepetitionWatchdog::factory(RepetitionConfig::default())),
            max_watchdog_retries: 2,
            max_truncation_retries: 2,
            cache_tail: true,
            tokenizer: None,
            task_id: "session".to_owned(),
            compaction: CompactionConfig::default(),
        }
    }

    /// Takes limits, price, effort, wire format and prompt variant from `models.toml` (§9.6).
    pub fn from_registry(
        registry: &ModelRegistry,
        model: &str,
        project_instructions: Option<String>,
    ) -> mc_tokens::Result<Self> {
        let spec = registry.require(model)?;
        let variant = spec
            .prompt_variant
            .as_deref()
            .map(PromptVariant::parse)
            .unwrap_or_default();
        let mut parts = PromptParts::new(variant);
        parts.project_instructions = project_instructions;
        let mut cfg = Self::new(model, build_system_prompt(&parts));
        cfg.price = spec.price;
        cfg.effort = spec.effort.clone();
        if let Some(max) = spec.max_output {
            cfg.max_tokens = max;
        }
        cfg.compaction.context_window = spec.context;
        cfg.wire = if spec.provider == "anthropic" {
            WireFormat::Anthropic
        } else {
            WireFormat::Responses
        };
        // The registry is the source of truth for the model's tokenizer (§9.6). With one, per-tool counts are
        // exact; without one they stay `Unknown` on the event while the ledger keeps its bytes/4 estimate.
        cfg.tokenizer = Some(spec.tokenizer_kind()?.build()?);
        Ok(cfg)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum AgentError {
    /// `budget.max_usd` is set but the model has no price, so the cap could not be enforced.
    PriceRequired,
    /// [`Agent::restore`] was given a transcript that breaks the tool-use invariant or whose turn stamps exceed
    /// the restored turn count.
    InvalidTranscript(String),
}

/// Session totals restored together with a transcript (see [`Agent::restore`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RestoredTotals {
    /// Requests issued before the snapshot; the next request is `turns + 1`.
    pub turns: u32,
    pub usage: Usage,
    pub usd: f64,
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PriceRequired => f.write_str("a $ budget needs a model price"),
            Self::InvalidTranscript(why) => write!(f, "invalid transcript: {why}"),
        }
    }
}

impl std::error::Error for AgentError {}

/// Frozen request prefix: identical bytes in every request of the session.
struct FrozenPrefix {
    system: Vec<ContentBlock>,
    tools: Vec<mc_llm::Tool>,
}

#[derive(Default)]
struct Retries {
    watchdog: u32,
    truncation: u32,
}

/// Refusal for `edit` and `write` when workspace writes were not granted.
///
/// Plan mode has its own message and is checked first. The tools stay registered so the
/// prompt-cache fingerprint does not change.
pub const WRITE_DENIED: &str = "Writes are disabled until allow_write is granted.";

/// One session: transcript, budget, ledger and the loop that advances them.
pub struct Agent {
    provider: Arc<dyn Provider>,
    registry: Arc<ToolRegistry>,
    ledger: Arc<dyn LedgerSink>,
    cfg: AgentConfig,
    prefix: FrozenPrefix,
    preamble_tokens: u32,
    plan_mode: bool,
    /// `false` refuses `edit` and `write` at dispatch. Tool definitions stay registered.
    allow_write: bool,
    replay_opaque_from: usize,
    transcript: Transcript,
    state: BudgetState,
    repeat: RepeatGuard,
    control: Arc<Control>,
    seen_invalidator: Option<Arc<dyn SeenInvalidator>>,
    evidence_by_entry: HashMap<usize, TrackedEntryEvidence>,
    last_request_tokens: u32,
    ranged_read_nudged: bool,
    deferred_compaction_len: Option<usize>,
}

impl Agent {
    pub fn new(
        provider: Arc<dyn Provider>,
        registry: ToolRegistry,
        cfg: AgentConfig,
        ledger: Arc<dyn LedgerSink>,
    ) -> Result<Self, AgentError> {
        if cfg.budget.max_usd.is_some() && cfg.price.is_none() {
            return Err(AgentError::PriceRequired);
        }
        let tools = registry.definitions();
        let system = vec![ContentBlock::Text(cfg.system_prompt.clone())];
        let counter = Counter(cfg.tokenizer.clone());
        let preamble_tokens =
            counter.count(&cfg.system_prompt) + counter.count(&serde_json::to_string(&tools).unwrap_or_default());
        Ok(Self {
            provider,
            registry: Arc::new(registry),
            ledger,
            repeat: RepeatGuard::new(cfg.repeat_hint_at, cfg.repeat_pause_at),
            prefix: FrozenPrefix { system, tools },
            preamble_tokens,
            plan_mode: false,
            // Hosts that have not applied a user grant keep today's edit behaviour.
            // `HostConfig::from_settings` turns this off when `allow_write` is denied.
            allow_write: true,
            replay_opaque_from: 0,
            cfg,
            transcript: Transcript::new(),
            state: BudgetState::default(),
            control: Arc::new(Control::default()),
            seen_invalidator: None,
            evidence_by_entry: HashMap::new(),
            last_request_tokens: 0,
            ranged_read_nudged: false,
            deferred_compaction_len: None,
        })
    }

    /// Attach a host store hook used to invalidate seen-line sets when compaction drops file evidence.
    pub fn set_seen_invalidator(&mut self, invalidator: Arc<dyn SeenInvalidator>) {
        self.seen_invalidator = Some(invalidator);
    }

    /// Changes the model between turns while retaining conversation and usage.
    pub fn switch_model(&mut self, provider: Arc<dyn Provider>, mut config: AgentConfig) -> Result<(), AgentError> {
        config.budget = self.cfg.budget.clone();
        if config.budget.max_usd.is_some() && config.price.is_none() {
            return Err(AgentError::PriceRequired);
        }
        self.replay_opaque_from = self.transcript.len();
        self.provider = provider;
        self.prefix.system = vec![ContentBlock::Text(config.system_prompt.clone())];
        let counter = Counter(config.tokenizer.clone());
        self.preamble_tokens = counter.count(&config.system_prompt)
            + counter.count(&serde_json::to_string(&self.prefix.tools).unwrap_or_default());
        self.cfg = config;
        self.last_request_tokens = 0;
        self.ranged_read_nudged = false;
        self.deferred_compaction_len = None;
        Ok(())
    }

    /// Replaces the conversation and session totals of an idle agent with saved ones, e.g. to resume a session
    /// after a restart. Budgets keep counting from the restored totals. Opaque provider blocks are replayed, so
    /// restore onto the model the transcript was recorded with. Rejects an invalid transcript and leaves the agent
    /// unchanged.
    pub fn restore(&mut self, transcript: Transcript, totals: RestoredTotals) -> Result<(), AgentError> {
        transcript.check_valid().map_err(AgentError::InvalidTranscript)?;
        if let Some(turn) = transcript.records().map(|(n, _)| n).max()
            && turn > totals.turns + 1
        {
            return Err(AgentError::InvalidTranscript(format!(
                "entry stamped with turn {turn} but only {} turns were issued",
                totals.turns
            )));
        }
        self.transcript = transcript;
        self.state = BudgetState::default();
        self.state.turns = totals.turns;
        self.state.usage = totals.usage;
        self.state.tokens = totals.usage.total_input() + u64::from(totals.usage.output);
        self.state.usd = totals.usd;
        self.replay_opaque_from = 0;
        self.evidence_by_entry.clear();
        self.last_request_tokens = 0;
        self.ranged_read_nudged = false;
        self.deferred_compaction_len = None;
        Ok(())
    }

    pub fn set_plan_mode(&mut self, enabled: bool) {
        self.plan_mode = enabled;
    }

    /// When `allowed` is false, `edit` and `write` are refused at dispatch with [`WRITE_DENIED`].
    ///
    /// Tool definitions are unchanged, so the prompt-cache fingerprint stays stable. Plan mode
    /// still wins when both apply: its message is returned first. Defaults to allowed.
    pub fn set_allow_write(&mut self, allowed: bool) {
        self.allow_write = allowed;
    }

    /// Append a system note the next request will see. The caller must hold the agent (session idle).
    pub fn push_system_note(&mut self, note: impl Into<String>) {
        let note = note.into();
        if !note.is_empty() {
            self.transcript.push(Entry::System(note));
        }
    }

    /// Move notes queued during a run onto the transcript. Safe at a turn boundary and at run end.
    pub fn flush_system_notes(&mut self) {
        for note in self.control.take_system_notes() {
            if !note.is_empty() {
                self.transcript.push(Entry::System(note));
            }
        }
    }

    /// Remote control (cancel / steer / queue) for this agent's runs.
    pub fn handle(&self) -> AgentHandle {
        AgentHandle {
            control: Arc::clone(&self.control),
        }
    }

    pub fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    pub fn config(&self) -> &AgentConfig {
        &self.cfg
    }

    /// Requests issued so far.
    pub fn turns(&self) -> u32 {
        self.state.turns
    }

    pub fn spent_usd(&self) -> f64 {
        self.state.usd
    }

    pub fn usage(&self) -> Usage {
        self.state.usage
    }

    /// Fingerprint of the frozen tool definitions (changes mean a prompt-cache miss).
    pub fn tools_fingerprint(&self) -> String {
        self.registry.fingerprint()
    }

    /// Appends `input` as a user message and runs until the model stops, the user interrupts or a budget trips.
    pub async fn run(&mut self, input: impl Into<String>, events: &EventSink) -> RunSummary {
        self.transcript.set_turn(self.state.turns + 1);
        self.transcript.push(Entry::User(input.into()));
        self.drive(events).await
    }

    /// Re-issues the request for a transcript that ended on a user message, tool results or a system note (for
    /// example after a provider error or a raised budget).
    pub async fn resume(&mut self, events: &EventSink) -> RunSummary {
        if matches!(self.transcript.entries().last(), None | Some(Entry::Assistant(_))) {
            return self.finish(FinishReason::Error("nothing to resume".into()), events);
        }
        self.drive(events).await
    }

    /// Appends `blocks` as a user message (text plus attachments) and runs until the model stops, the user
    /// interrupts or a budget trips. Same lifecycle as [`run`](Self::run), without flattening content to text.
    pub async fn run_blocks(&mut self, blocks: Vec<ContentBlock>, events: &EventSink) -> RunSummary {
        self.transcript.set_turn(self.state.turns + 1);
        self.transcript.push(Entry::UserBlocks(blocks));
        self.drive(events).await
    }

    /// Whether the current model accepts image content. Checked before an attachment is submitted so an
    /// unsupported image is refused instead of being dropped by a provider encoder.
    pub fn supports_vision(&self) -> bool {
        self.provider.caps(&self.cfg.model).vision
    }

    /// Manually compacts older transcript entries using the configured retention policy while preserving
    /// paired tool calls/results, recent user intent, and seen-set invariants (PLAN.md §11, §28.7).
    pub fn compact_now(&mut self) -> CompactionOutcome {
        let Some((from, to)) = compaction::plan_compaction_range(&self.transcript, &self.cfg.compaction, 1) else {
            return CompactionOutcome::NotNeeded;
        };
        match self.compact_range(from, to) {
            Ok(outcome) => outcome,
            Err(reason) => CompactionOutcome::Deferred { reason },
        }
    }

    /// Compacts an explicit `[from, to)` entry range if boundaries and seen-set invariants hold.
    pub fn compact_range(&mut self, from: usize, to: usize) -> Result<CompactionOutcome, String> {
        self.transcript
            .validate_compaction_range(from, to, self.transcript.len())?;

        let collected = compaction::collect_evidence(&self.transcript, from, to, &self.evidence_by_entry);
        if !collected.forgotten.is_empty() || !collected.untracked_file_paths.is_empty() {
            let Some(invalidator) = &self.seen_invalidator else {
                return Ok(CompactionOutcome::Deferred {
                    reason: "cannot enforce seen-set invalidation without a store invalidator".into(),
                });
            };
            if let InvalidationOutcome::Deferred { reason } = invalidator.invalidate_compacted(
                &collected.forgotten,
                &collected.still_live,
                &collected.untracked_file_paths,
            ) {
                return Ok(CompactionOutcome::Deferred { reason });
            }
        }

        let forgotten_evidence = collected.forgotten.len();
        let record = compaction::build_compaction_record(
            &self.transcript,
            from,
            to,
            collected.record_evidence,
            self.replay_opaque_from,
            self.cfg.wire,
            &self.cfg.model,
        );
        self.transcript.compact(record)?;
        self.last_request_tokens = 0;
        self.ranged_read_nudged = false;
        self.deferred_compaction_len = None;
        Ok(CompactionOutcome::Compacted {
            from,
            to,
            forgotten_evidence,
        })
    }

    // ---- loop -----------------------------------------------------------------------------------------------

    async fn drive(&mut self, tx: &EventSink) -> RunSummary {
        let cancel = self.control.begin();
        let mut retries = Retries::default();
        let reason = loop {
            if cancel.is_cancelled() {
                break FinishReason::Interrupted;
            }
            if let Some(kind) = self.state.exceeded(&self.cfg.budget) {
                emit(
                    tx,
                    AgentEvent::Guard {
                        kind: "budget_exhausted".into(),
                        detail: kind.as_str().into(),
                    },
                );
                break FinishReason::Budget(kind);
            }
            self.maybe_compact_at_turn_boundary(tx);
            if let Some(reason) = self.turn(tx, &cancel, &mut retries).await {
                break reason;
            }
        };
        self.finish(reason, tx)
    }

    fn maybe_compact_at_turn_boundary(&mut self, tx: &EventSink) {
        let Some(window) = self.cfg.compaction.context_window else {
            return;
        };
        if window == 0 {
            return;
        }
        let counter = Counter(self.cfg.tokenizer.clone());
        let estimated = compaction::estimate_live_tokens(
            &self.transcript,
            self.cfg.wire,
            self.replay_opaque_from,
            Some(&self.cfg.model),
            self.preamble_tokens,
            |text| counter.count(text),
        );
        let current_tokens = self.last_request_tokens.max(estimated);
        let compact_threshold = ((window as f64) * self.cfg.compaction.compact_fraction).ceil() as u32;
        if current_tokens >= compact_threshold {
            if self.deferred_compaction_len == Some(self.transcript.len()) {
                return;
            }
            let min_entries = self.cfg.compaction.min_compact_entries;
            let Some((from, to)) =
                compaction::plan_compaction_range(&self.transcript, &self.cfg.compaction, min_entries)
            else {
                return;
            };
            match self.compact_range(from, to) {
                Ok(CompactionOutcome::Compacted {
                    from,
                    to,
                    forgotten_evidence,
                }) => {
                    emit(
                        tx,
                        AgentEvent::Guard {
                            kind: "compaction".into(),
                            detail: format!(
                                "compacted entries {from}..{to} ({forgotten_evidence} file evidence handle(s) invalidated)"
                            ),
                        },
                    );
                }
                Ok(CompactionOutcome::Deferred { reason }) | Err(reason) => {
                    self.deferred_compaction_len = Some(self.transcript.len());
                    emit(
                        tx,
                        AgentEvent::Guard {
                            kind: "compaction_deferred".into(),
                            detail: reason,
                        },
                    );
                }
                Ok(CompactionOutcome::NotNeeded) => {}
            }
            return;
        }

        let nudge_threshold = ((window as f64) * self.cfg.compaction.nudge_fraction).ceil() as u32;
        if !self.ranged_read_nudged && current_tokens >= nudge_threshold {
            self.ranged_read_nudged = true;
            self.transcript.push(Entry::System(
                "[context >=40%: prefer ranged reads and concise tool outputs]".into(),
            ));
            emit(
                tx,
                AgentEvent::Guard {
                    kind: "context_nudge".into(),
                    detail: "context reached 40%; preferring ranged reads".into(),
                },
            );
        }
    }

    /// One request cycle. `None` = go around again.
    async fn turn(
        &mut self,
        tx: &EventSink,
        cancel: &CancellationToken,
        retries: &mut Retries,
    ) -> Option<FinishReason> {
        self.state.turns += 1;
        let turn = self.state.turns;
        self.transcript.set_turn(turn);
        self.flush_system_notes();
        self.emit_warnings(tx);

        let started = Instant::now();
        let streamed = self.stream_response(turn, cancel, tx).await;
        let latency_ms = started.elapsed().as_millis() as u64;
        let complete = matches!(streamed.end, End::Complete);
        self.record_request(turn, &streamed, latency_ms, !complete, tx);

        match &streamed.end {
            End::Failed(msg) => {
                emit(tx, AgentEvent::Error { message: msg.clone() });
                return Some(FinishReason::Error(msg.clone()));
            }
            End::Aborted(why) => {
                retries.watchdog += 1;
                self.ledger_guard(
                    turn,
                    "watchdog",
                    streamed.drafts.len() as u32,
                    Some(self.estimate_tokens(&streamed)),
                );
                emit(
                    tx,
                    AgentEvent::Guard {
                        kind: "watchdog".into(),
                        detail: why.clone(),
                    },
                );
                if retries.watchdog > self.cfg.max_watchdog_retries {
                    let msg = format!("runaway response: {why}");
                    emit(tx, AgentEvent::Error { message: msg.clone() });
                    return Some(FinishReason::Error(msg));
                }
                self.transcript.push(Entry::System(format!(
                    "[runaway guard: your previous response was cancelled ({why}). It was discarded; nothing in it ran. \
                     Re-plan with smaller, non-repeating steps.]"
                )));
                emit(tx, AgentEvent::TurnDone { turn, stop: None });
                return None;
            }
            End::Cancelled => {
                self.commit_interrupted(turn, &streamed, tx);
                emit(tx, AgentEvent::TurnDone { turn, stop: None });
                return Some(FinishReason::Interrupted);
            }
            End::Complete => {}
        }

        let stop = streamed.stop.clone();
        match classify_stop(stop.as_ref()) {
            StopClass::Truncated => {
                let dropped = streamed.drafts.len();
                self.commit_without_calls(&streamed, "[truncated]");
                if dropped == 0 {
                    emit(tx, AgentEvent::TurnDone { turn, stop });
                    return Some(FinishReason::Truncated);
                }
                self.ledger_guard(turn, "truncated_calls", dropped as u32, None);
                emit(
                    tx,
                    AgentEvent::Guard {
                        kind: "truncated_calls".into(),
                        detail: format!("{dropped} tool call(s) not run: the response hit the output limit"),
                    },
                );
                retries.truncation += 1;
                emit(tx, AgentEvent::TurnDone { turn, stop });
                if retries.truncation > self.cfg.max_truncation_retries {
                    return Some(FinishReason::Truncated);
                }
                self.transcript.push(Entry::System(
                    "[the response hit the output limit; its tool call(s) were not run. Retry with smaller steps: \
                     fewer lines per edit, read ranges instead of whole files.]"
                        .into(),
                ));
                None
            }
            StopClass::Refused => {
                self.commit_without_calls(&streamed, "[refused]");
                emit(
                    tx,
                    AgentEvent::Error {
                        message: "the model refused the request".into(),
                    },
                );
                emit(tx, AgentEvent::TurnDone { turn, stop });
                Some(FinishReason::Refused)
            }
            StopClass::Unknown(s) if !streamed.drafts.is_empty() => {
                self.commit_without_calls(&streamed, "[stopped]");
                let msg = format!("unrecognized stop reason `{s}`; tool calls were not run");
                emit(tx, AgentEvent::Error { message: msg.clone() });
                emit(tx, AgentEvent::TurnDone { turn, stop });
                Some(FinishReason::Error(msg))
            }
            StopClass::Normal | StopClass::Unknown(_) => self.complete_turn(turn, streamed, stop, tx, cancel).await,
        }
    }

    /// A normally finished response: record it, run its calls, append the results.
    async fn complete_turn(
        &mut self,
        turn: u32,
        streamed: Streamed,
        stop: Option<StopReason>,
        tx: &EventSink,
        cancel: &CancellationToken,
    ) -> Option<FinishReason> {
        let (blocks, parsed) = assemble(&streamed, Keep::All, turn);
        if !blocks.is_empty() {
            self.transcript.push(Entry::Assistant(blocks));
        }

        if parsed.is_empty() {
            emit(tx, AgentEvent::TurnDone { turn, stop });
            let steer = self.control.take_steer();
            if !steer.is_empty() {
                let text = steer.join("\n\n");
                emit(
                    tx,
                    AgentEvent::UserMessage {
                        text: text.clone(),
                        kind: InjectKind::Steer,
                    },
                );
                self.transcript.push(Entry::User(text));
                return None;
            }
            if let Some(text) = self.control.pop_queue() {
                emit(
                    tx,
                    AgentEvent::UserMessage {
                        text: text.clone(),
                        kind: InjectKind::Queued,
                    },
                );
                self.transcript.push(Entry::User(text));
                return None;
            }
            return Some(FinishReason::Done);
        }

        let (results, pause, system_notes, evidence) = self.execute_calls(parsed, turn, cancel, tx).await;
        let notes = if cancel.is_cancelled() {
            Vec::new()
        } else {
            let notes = self.control.take_steer();
            for text in &notes {
                emit(
                    tx,
                    AgentEvent::UserMessage {
                        text: text.clone(),
                        kind: InjectKind::Steer,
                    },
                );
            }
            notes
        };
        let entry_idx = self.transcript.len();
        self.transcript.push(Entry::ToolResults { results, notes });
        if !evidence.handles.is_empty() || !evidence.untracked_paths.is_empty() {
            self.evidence_by_entry.insert(entry_idx, evidence);
        } else {
            self.evidence_by_entry
                .insert(entry_idx, TrackedEntryEvidence::default());
        }
        if !cancel.is_cancelled() {
            for note in system_notes {
                self.transcript.push(Entry::System(note));
            }
        }
        emit(tx, AgentEvent::TurnDone { turn, stop });
        if cancel.is_cancelled() {
            return Some(FinishReason::Interrupted);
        }
        pause.map(FinishReason::NeedsUser)
    }

    // ---- streaming ------------------------------------------------------------------------------------------

    fn build_request(&self) -> Request {
        let messages = self
            .transcript
            .lower_for(self.cfg.wire, self.replay_opaque_from, Some(&self.cfg.model));
        let mut system = self.prefix.system.clone();
        if self.plan_mode {
            system.push(ContentBlock::Text(
                "Plan mode: inspect and propose a plan. Workspace changes and shell commands are disabled. The plan tool can record checklist steps.".into(),
            ));
        }
        let mut cache_breakpoints = Vec::new();
        if !self.prefix.system.is_empty() {
            cache_breakpoints.push(CacheBreakpoint {
                scope: CacheScope::System,
                index: Some(self.prefix.system.len() - 1),
            });
        }
        if self.cfg.cache_tail && !messages.is_empty() {
            cache_breakpoints.push(CacheBreakpoint {
                scope: CacheScope::Message,
                index: Some(messages.len() - 1),
            });
        }
        Request {
            model: self.cfg.model.clone(),
            system,
            tools: self.prefix.tools.clone(),
            messages,
            cache_breakpoints,
            effort: self.cfg.effort.clone(),
            max_tokens: self.cfg.max_tokens,
            prompt_cache_key: self.cfg.prompt_cache_key.clone(),
            previous_response_id: None,
        }
    }

    async fn stream_response(&self, _turn: u32, cancel: &CancellationToken, tx: &EventSink) -> Streamed {
        let mut out = Streamed::default();
        let mut stream = self.provider.stream(self.build_request());
        let mut watchdog = self.cfg.watchdog.as_ref().map(|f| f());
        out.end = End::Complete;
        loop {
            let item = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    out.end = End::Cancelled;
                    break;
                }
                item = stream.next() => item,
            };
            let Some(item) = item else { break };
            let event = match item {
                Ok(e) => e,
                Err(e) => {
                    out.end = End::Failed(e.to_string());
                    break;
                }
            };
            let mut verdict = None;
            match event {
                Event::TextDelta(t) => {
                    out.chars += t.len();
                    emit(tx, AgentEvent::TextDelta(t.clone()));
                    if let Some(w) = watchdog.as_mut() {
                        verdict = w.observe(StreamKind::Text, "text", &t);
                    }
                    match out.blocks.last_mut() {
                        Some(Block::Text(s)) => s.push_str(&t),
                        _ => out.blocks.push(Block::Text(t)),
                    }
                }
                Event::ThinkingDelta(_) => emit(tx, AgentEvent::Thinking),
                Event::Retrying(notice) => emit(
                    tx,
                    AgentEvent::Retrying {
                        attempt: notice.attempt,
                        max_retries: notice.max_retries,
                        delay_ms: notice.delay_ms,
                        reason: notice.reason,
                    },
                ),
                Event::ReasoningSummaryDelta(t) => emit(tx, AgentEvent::ReasoningSummaryDelta(t)),
                Event::ThinkingBlock(b) => out.blocks.push(Block::Thinking(b)),
                Event::ToolCallStart { id, name } => {
                    emit(
                        tx,
                        AgentEvent::ToolStarted {
                            id: id.clone(),
                            name: name.clone(),
                        },
                    );
                    out.blocks.push(Block::Call(out.drafts.len()));
                    // The parser exists only for `edit`. Every other tool pays an empty `Option`.
                    let preview = (name == "edit").then(EditPreview::new);
                    out.drafts.push(Draft {
                        id,
                        name,
                        args: String::new(),
                        preview,
                        ended: false,
                    });
                }
                Event::ToolArgsDelta { id, delta } => {
                    out.chars += delta.len();
                    emit(
                        tx,
                        AgentEvent::ToolArgsDelta {
                            id: id.clone(),
                            delta: delta.clone(),
                        },
                    );
                    if let Some(w) = watchdog.as_mut() {
                        verdict = w.observe(StreamKind::ToolArgs, &id, &delta);
                    }
                    let preview = match out.drafts.iter().rposition(|d| d.id == id) {
                        Some(index) => out.drafts[index].push_args(&delta),
                        None => Vec::new(),
                    };
                    emit_preview(tx, &id, preview);
                }
                Event::ToolCallEnd { id, .. } => {
                    let preview = match out.drafts.iter().rposition(|d| d.id == id) {
                        Some(index) => {
                            out.drafts[index].ended = true;
                            out.drafts[index].finish_preview()
                        }
                        None => Vec::new(),
                    };
                    emit_preview(tx, &id, preview);
                }
                Event::Usage(u) => {
                    // Providers send partial usage (Anthropic: input first, output last); fields never
                    // overlap, and repeated cumulative reports must not double count.
                    out.usage.input = out.usage.input.max(u.input);
                    out.usage.cache_write = out.usage.cache_write.max(u.cache_write);
                    out.usage.cache_read = out.usage.cache_read.max(u.cache_read);
                    out.usage.output = out.usage.output.max(u.output);
                    out.usage.reasoning = out.usage.reasoning.max(u.reasoning);
                }
                Event::Stop(s) => out.stop = Some(s),
            }
            if let Some(reason) = verdict {
                out.end = End::Aborted(reason);
                break;
            }
        }
        out
    }

    // ---- committing partial / dropped responses ---------------------------------------------------------------

    /// Stores a response whose tool calls must not run (truncated, refused, unknown stop).
    fn commit_without_calls(&mut self, streamed: &Streamed, placeholder: &str) {
        let (mut blocks, _) = assemble(streamed, Keep::None, 0);
        if !blocks.iter().any(|b| matches!(b, AssistantBlock::Text(_))) {
            blocks.push(AssistantBlock::Text(placeholder.to_owned()));
        }
        self.transcript.push(Entry::Assistant(blocks));
    }

    /// Cancel during streaming: keep finished blocks, answer finished calls with `interrupted by user`.
    fn commit_interrupted(&mut self, turn: u32, streamed: &Streamed, tx: &EventSink) {
        let (blocks, parsed) = assemble(streamed, Keep::Ended, turn);
        if !blocks
            .iter()
            .any(|b| matches!(b, AssistantBlock::Text(_) | AssistantBlock::Call(_)))
        {
            return;
        }
        self.transcript.push(Entry::Assistant(blocks));
        if parsed.is_empty() {
            return;
        }
        let counter = Counter(self.cfg.tokenizer.clone());
        let results = parsed
            .iter()
            .map(|c| {
                emit(
                    tx,
                    AgentEvent::ToolResult {
                        id: c.id.clone(),
                        name: c.name.clone(),
                        text: INTERRUPTED_NOT_RUN.into(),
                        is_error: true,
                        origin: ResultOrigin::Interrupted,
                        command: None,
                        tokens: Some(tool_tokens(&counter, &c.args, INTERRUPTED_NOT_RUN)),
                    },
                );
                CallResult {
                    id: c.id.clone(),
                    text: INTERRUPTED_NOT_RUN.into(),
                    is_error: true,
                }
            })
            .collect();
        self.ledger_guard(turn, "interrupted", parsed.len() as u32, None);
        let entry_idx = self.transcript.len();
        self.transcript.push(Entry::ToolResults {
            results,
            notes: Vec::new(),
        });
        self.evidence_by_entry
            .insert(entry_idx, TrackedEntryEvidence::default());
    }

    // ---- tool execution -------------------------------------------------------------------------------------

    async fn execute_calls(
        &mut self,
        parsed: Vec<ParsedCall>,
        turn: u32,
        cancel: &CancellationToken,
        tx: &EventSink,
    ) -> (Vec<CallResult>, Option<String>, Vec<String>, TrackedEntryEvidence) {
        let cap = self.cfg.max_calls_per_message;
        let plan = guard::plan_message(&parsed, cap);
        let counter = Counter(self.cfg.tokenizer.clone());
        let mut slots: Vec<Option<CallResult>> = vec![None; parsed.len()];
        let mut jobs: Vec<Job> = Vec::new();
        let mut job_slot: Vec<usize> = Vec::new();
        let (mut dup_dropped, mut dup_saved, mut cap_dropped) = (0u32, 0u32, 0u32);

        for (i, call) in parsed.iter().enumerate() {
            if let Some(text) = plan[i].text(cap) {
                let is_error = matches!(plan[i], Disposition::TooMany { .. });
                match plan[i] {
                    Disposition::Duplicate { .. } => {
                        dup_dropped += 1;
                        dup_saved += counter.count(&canonical_string(&call.args));
                    }
                    _ => cap_dropped += 1,
                }
                slots[i] = Some(self.answer(call, text, is_error, ResultOrigin::Guard, &counter, tx));
                continue;
            }
            if let Some(err) = &call.parse_error {
                let text = format!("invalid arguments: {err}");
                slots[i] = Some(self.reject(call, text, turn, &counter, tx));
                continue;
            }
            if let Some(text) = self.dispatch_denial(&call.name) {
                slots[i] = Some(self.reject(call, text, turn, &counter, tx));
                continue;
            }
            let Some(tool) = self.registry.get(&call.name) else {
                let names: Vec<&str> = self.registry.names().collect();
                let text = format!("unknown tool `{}`; available: {}", call.name, names.join(", "));
                slots[i] = Some(self.reject(call, text, turn, &counter, tx));
                continue;
            };
            jobs.push(Job {
                id: call.id.clone(),
                name: call.name.clone(),
                effect: classify(tool.as_ref(), &call.args),
                tool: Arc::clone(tool),
                args: call.args.clone(),
            });
            job_slot.push(i);
        }
        if dup_dropped > 0 {
            self.ledger_guard(turn, "duplicate_calls", dup_dropped, Some(dup_saved));
            emit(
                tx,
                AgentEvent::Guard {
                    kind: "duplicate_calls".into(),
                    detail: format!("{dup_dropped} identical call(s) skipped"),
                },
            );
        }
        if cap_dropped > 0 {
            self.ledger_guard(turn, "too_many_calls", cap_dropped, None);
            emit(
                tx,
                AgentEvent::Guard {
                    kind: "too_many_calls".into(),
                    detail: format!("{cap_dropped} call(s) beyond the cap of {cap} skipped"),
                },
            );
        }

        let mut pause: Option<String> = None;
        let outcomes = {
            let repeat = &mut self.repeat;
            let ledger = &*self.ledger;
            let pause = &mut pause;
            let counter = &counter;
            scheduler::run_jobs(jobs, turn, cancel, tx, |job, mut result| {
                match repeat.record(&job.name, &job.args, result.is_error) {
                    RepeatVerdict::Ok => {}
                    RepeatVerdict::Hint { count } => {
                        result.text.push('\n');
                        result.text.push_str(&loop_hint(count));
                    }
                    RepeatVerdict::Pause { count } => {
                        result.text.push('\n');
                        result.text.push_str(&loop_hint(count));
                        *pause = Some(format!(
                            "`{}` failed {count}× with identical arguments; waiting for the user",
                            job.name
                        ));
                    }
                }
                record_call(ledger, turn, &job.name, &job.args, &result, counter);
                emit(
                    tx,
                    AgentEvent::ToolResult {
                        id: job.id.clone(),
                        name: job.name.clone(),
                        text: result.text.clone(),
                        is_error: result.is_error,
                        origin: ResultOrigin::Tool,
                        command: result.command.clone(),
                        tokens: Some(tool_tokens(counter, &job.args, &result.text)),
                    },
                );
                result
            })
            .await
        };
        if let Some(msg) = &pause {
            self.ledger_guard(turn, "repeated_failure", 1, None);
            emit(
                tx,
                AgentEvent::Guard {
                    kind: "repeated_failure".into(),
                    detail: msg.clone(),
                },
            );
        }

        let mut interrupted = 0u32;
        let mut system_notes = Vec::new();
        let mut evidence = TrackedEntryEvidence::default();
        for (outcome, &i) in outcomes.into_iter().zip(&job_slot) {
            let call = &parsed[i];
            slots[i] = Some(match outcome {
                Outcome::Done(r) => {
                    if let Some(note) = r.system_note {
                        system_notes.push(note);
                    }
                    if r.evidence_tracked {
                        evidence.handles.extend(r.evidence);
                    } else if compaction::is_file_evidence_tool(&call.name) && (!r.is_error || call.name == "edit") {
                        let paths = compaction::extract_paths_from_args(&call.name, &call.args);
                        if paths.is_empty() {
                            evidence.untracked_paths.push("<unknown>".to_owned());
                        } else {
                            evidence.untracked_paths.extend(paths);
                        }
                    }
                    CallResult {
                        id: call.id.clone(),
                        text: r.text,
                        is_error: r.is_error,
                    }
                }
                Outcome::Interrupted { started } => {
                    interrupted += 1;
                    let text = if started { INTERRUPTED } else { INTERRUPTED_NOT_RUN };
                    self.answer(call, text.into(), true, ResultOrigin::Interrupted, &counter, tx)
                }
            });
        }
        if interrupted > 0 {
            self.ledger_guard(turn, "interrupted", interrupted, None);
        }
        let results = slots.into_iter().map(|s| s.expect("every call has a result")).collect();
        (results, pause, system_notes, evidence)
    }

    /// Why this call must not run. Plan mode is checked first so its message stays stable.
    /// `edit` and `write` are then refused when workspace writes were not granted. `read`,
    /// `search` and `run` are not write tools; `run` is omitted from the registry instead.
    fn dispatch_denial(&self, name: &str) -> Option<String> {
        if self.plan_mode && !allowed_in_plan(name) {
            return Some(
                "Plan mode permits only read, search, plan and ask. Ask the user to switch to Build to make changes."
                    .into(),
            );
        }
        if !self.allow_write && matches!(name, "edit" | "write") {
            return Some(WRITE_DENIED.to_owned());
        }
        None
    }

    /// Result for a call that never ran because of an argument/tool error.
    fn reject(&self, call: &ParsedCall, text: String, turn: u32, counter: &Counter, tx: &EventSink) -> CallResult {
        let failed = ToolResult::error(text.clone());
        record_call(&*self.ledger, turn, &call.name, &call.args, &failed, counter);
        self.answer(call, text, true, ResultOrigin::Rejected, counter, tx)
    }

    fn answer(
        &self,
        call: &ParsedCall,
        text: String,
        is_error: bool,
        origin: ResultOrigin,
        counter: &Counter,
        tx: &EventSink,
    ) -> CallResult {
        emit(
            tx,
            AgentEvent::ToolResult {
                id: call.id.clone(),
                name: call.name.clone(),
                text: text.clone(),
                is_error,
                origin,
                command: None,
                tokens: Some(tool_tokens(counter, &call.args, &text)),
            },
        );
        CallResult {
            id: call.id.clone(),
            text,
            is_error,
        }
    }

    // ---- accounting -----------------------------------------------------------------------------------------

    fn estimate_tokens(&self, streamed: &Streamed) -> u32 {
        (streamed.chars as u32).div_ceil(4)
    }

    /// Books one request: budget, ledger row, usage event, budget warnings.
    fn record_request(&mut self, turn: u32, streamed: &Streamed, latency_ms: u64, estimate: bool, tx: &EventSink) {
        let mut usage = streamed.usage;
        if estimate && usage.output == 0 {
            usage.output = self.estimate_tokens(streamed);
        }
        let usd = self.cfg.price.map(|p| p.cost_usd(&usage));
        self.state.record(&usage, usd);
        self.last_request_tokens = usage
            .total_input()
            .saturating_add(u64::from(usage.output))
            .min(u32::MAX as u64) as u32;
        let ratio = usage.cache_hit_ratio();
        self.ledger
            .record(LedgerEvent::Request(mc_tokens::ledger::RequestEvent {
                turn,
                model: self.cfg.model.clone(),
                usage,
                usd,
                latency_ms: Some(latency_ms),
                startup_tax: Some(self.preamble_tokens),
                cache_hit_ratio: (usage.total_input() > 0).then_some(ratio),
            }));
        emit(tx, AgentEvent::Usage { turn, usage, usd });
        self.emit_warnings(tx);
    }

    fn emit_warnings(&mut self, tx: &EventSink) {
        for (kind, used, limit) in self.state.warnings(&self.cfg.budget) {
            emit(tx, AgentEvent::BudgetWarning { kind, used, limit });
        }
    }

    fn ledger_guard(&self, turn: u32, kind: &str, dropped: u32, saved_tok_est: Option<u32>) {
        self.ledger.record(LedgerEvent::Guard(mc_tokens::ledger::GuardEvent {
            turn,
            kind: kind.to_owned(),
            dropped: Some(dropped),
            saved_tok_est,
        }));
    }

    fn finish(&mut self, reason: FinishReason, tx: &EventSink) -> RunSummary {
        let undelivered = self.control.end();
        self.ledger.record(LedgerEvent::Task(mc_tokens::ledger::TaskEvent {
            id: self.cfg.task_id.clone(),
            done: Some(reason == FinishReason::Done),
            usd: self.cfg.price.map(|_| self.state.usd),
            turns: Some(self.state.turns),
            out: Some(self.state.usage.output),
            ctx_peak: Some(self.state.ctx_peak),
        }));
        let summary = RunSummary {
            reason,
            turns: self.state.turns,
            usage: self.state.usage,
            usd: self.state.usd,
            undelivered,
        };
        emit(tx, AgentEvent::Finished(summary.clone()));
        summary
    }
}

const INTERRUPTED: &str = "interrupted by user";
const INTERRUPTED_NOT_RUN: &str = "interrupted by user; not run";

/// Plan mode keeps read-only tools, questions and the checklist. Mutations stay denied at dispatch.
fn allowed_in_plan(name: &str) -> bool {
    matches!(name, "read" | "search" | "plan" | "ask")
}

fn emit(tx: &EventSink, event: AgentEvent) {
    let _ = tx.send(event);
}

fn emit_preview(tx: &EventSink, id: &str, events: Vec<PatchEvent>) {
    for event in events {
        emit(
            tx,
            AgentEvent::PatchPreview {
                id: id.to_owned(),
                event,
            },
        );
    }
}

fn record_call(ledger: &dyn LedgerSink, turn: u32, tool: &str, args: &Value, result: &ToolResult, counter: &Counter) {
    let info = &result.ledger;
    ledger.record(LedgerEvent::Call(mc_tokens::ledger::ToolCallEvent {
        turn,
        tool: tool.to_owned(),
        fmt: info.fmt.clone(),
        arg_tok: Some(info.arg_tok.unwrap_or_else(|| counter.count(&canonical_string(args)))),
        ops: info.ops,
        files: info.files,
        recoveries: info.recoveries.clone(),
        ok: Some(!result.is_error),
    }));
    ledger.record(LedgerEvent::Result(mc_tokens::ledger::ToolResultEvent {
        turn,
        tool: tool.to_owned(),
        tok: Some(info.result_tok.unwrap_or_else(|| counter.count(&result.text))),
        kind: info
            .kind
            .clone()
            .or_else(|| Some(if result.is_error { "error" } else { "ok" }.to_owned())),
        remapped: info.remapped,
        diag_new: info.diag_new,
        lines: info.lines,
        summary: info.summary,
        dedup: info.dedup,
        seen_added: info.seen_added,
    }));
}

/// Token estimates for ledger rows: the configured tokenizer, or bytes / 4.
struct Counter(Option<Arc<dyn Tokenizer>>);

impl Counter {
    fn count(&self, text: &str) -> u32 {
        match &self.0 {
            Some(t) => t.count(text).min(u32::MAX as usize) as u32,
            None => (text.len() as u32).div_ceil(4),
        }
    }

    /// Counts for the event stream. Without a tokenizer the count is explicitly `Unknown` rather than a guess;
    /// the ledger still carries the bytes/4 estimate from [`Self::count`].
    fn token_count(&self, text: &str) -> TokenCount {
        match &self.0 {
            Some(t) => TokenCount::known(t.count(text)),
            None => TokenCount::Unknown,
        }
    }
}

/// Builds the counts emitted on a `ToolResult`. The same `Counter` feeds the ledger rows, so the two agree
/// whenever a tokenizer is configured.
fn tool_tokens(counter: &Counter, args: &Value, text: &str) -> ToolTokens {
    ToolTokens::new(counter.token_count(&canonical_string(args)), counter.token_count(text))
}

// ---- stream bookkeeping ---------------------------------------------------------------------------------------

enum Block {
    Thinking(OpaqueBlock),
    Text(String),
    /// Index into `Streamed::drafts`.
    Call(usize),
}

/// Incremental `edit` preview. Dropped after a wire error, the byte cap, or [`EditPreview::finish`].
///
/// Failures become [`PatchEvent::Error`] and stop this preview only. The draft's `args` string, which execution
/// parses, is never rewritten here. Tag lookup against the snapshot store is deferred: the loop has no store.
struct EditPreview {
    stream: JsonPatchStream,
    stopped: bool,
}

impl EditPreview {
    fn new() -> Self {
        Self {
            stream: JsonPatchStream::new(),
            stopped: false,
        }
    }

    fn feed(&mut self, delta: &str) -> Vec<PatchEvent> {
        if self.stopped {
            return Vec::new();
        }
        let used = self.stream.decoded().len();
        if used.saturating_add(delta.len()) > PREVIEW_BYTE_CAP {
            self.stopped = true;
            return vec![preview_error(
                used,
                format!("edit preview stopped after {PREVIEW_BYTE_CAP} bytes"),
            )];
        }
        match self.stream.feed(delta) {
            Ok(events) => events,
            Err(err) => {
                self.stopped = true;
                vec![preview_error(self.stream.decoded().len(), err.to_string())]
            }
        }
    }

    fn finish(mut self) -> Vec<PatchEvent> {
        if self.stopped {
            return Vec::new();
        }
        match self.stream.finish() {
            Ok(events) => events,
            Err(err) => vec![preview_error(self.stream.decoded().len(), err.to_string())],
        }
    }
}

/// A JSON or cap failure reported on the preview channel. `Unexpected` is the parser's generic kind; the
/// message is the wire error, not an Appendix C parse line.
fn preview_error(at: usize, message: String) -> PatchEvent {
    PatchEvent::Error {
        error: ParseError {
            kind: ParseErrorKind::Unexpected,
            message,
            span: Span {
                start_byte: at,
                end_byte: at,
                start_line: 1,
                end_line: 1,
            },
        },
    }
}

struct Draft {
    id: String,
    name: String,
    args: String,
    /// `Some` only when `name` is `edit`.
    preview: Option<EditPreview>,
    ended: bool,
}

impl Draft {
    /// Appends `delta` to the real arguments and, for `edit`, returns any new preview events.
    fn push_args(&mut self, delta: &str) -> Vec<PatchEvent> {
        self.args.push_str(delta);
        let Some(mut preview) = self.preview.take() else {
            return Vec::new();
        };
        let events = preview.feed(delta);
        if !preview.stopped {
            self.preview = Some(preview);
        }
        events
    }

    /// Flushes the parser at the end of the call. A stopped preview yields nothing.
    fn finish_preview(&mut self) -> Vec<PatchEvent> {
        match self.preview.take() {
            Some(preview) => preview.finish(),
            None => Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
enum End {
    Complete,
    Cancelled,
    Aborted(String),
    Failed(String),
}

struct Streamed {
    blocks: Vec<Block>,
    drafts: Vec<Draft>,
    stop: Option<StopReason>,
    usage: Usage,
    chars: usize,
    end: End,
}

impl Default for Streamed {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            drafts: Vec::new(),
            stop: None,
            usage: Usage::default(),
            chars: 0,
            end: End::Complete,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// Every call.
    All,
    /// Only calls whose arguments finished streaming.
    Ended,
    /// No calls.
    None,
}

/// Turns streamed blocks into transcript blocks plus the parsed calls that were kept.
fn assemble(streamed: &Streamed, keep: Keep, turn: u32) -> (Vec<AssistantBlock>, Vec<ParsedCall>) {
    let mut blocks = Vec::new();
    let mut calls = Vec::new();
    for block in &streamed.blocks {
        match block {
            Block::Thinking(o) => blocks.push(AssistantBlock::Thinking(o.clone())),
            Block::Text(t) => blocks.push(AssistantBlock::Text(t.clone())),
            Block::Call(i) => {
                let d = &streamed.drafts[*i];
                if keep == Keep::None || (keep == Keep::Ended && !d.ended) {
                    continue;
                }
                let (args, parse_error) = parse_args(&d.args);
                let id = if d.id.is_empty() {
                    format!("call_{turn}_{}", calls.len())
                } else {
                    d.id.clone()
                };
                blocks.push(AssistantBlock::Call(CallRecord {
                    id: id.clone(),
                    name: d.name.clone(),
                    args: args.clone(),
                }));
                calls.push(ParsedCall {
                    id,
                    name: d.name.clone(),
                    args,
                    parse_error,
                });
            }
        }
    }
    (blocks, calls)
}

fn parse_args(raw: &str) -> (Value, Option<String>) {
    if raw.trim().is_empty() {
        return (Value::Object(Default::default()), None);
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(v @ Value::Object(_)) => (v, None),
        Ok(_) => (Value::Object(Default::default()), Some("expected a JSON object".into())),
        Err(e) => (Value::Object(Default::default()), Some(e.to_string())),
    }
}

enum StopClass {
    Normal,
    Truncated,
    Refused,
    Unknown(String),
}

/// Anything that might mean "cut off" or "refused" blocks tool execution; only known-good reasons run tools.
fn classify_stop(stop: Option<&StopReason>) -> StopClass {
    match stop {
        None => StopClass::Unknown("none".into()),
        Some(StopReason::EndTurn | StopReason::ToolUse) => StopClass::Normal,
        Some(StopReason::MaxTokens) => StopClass::Truncated,
        Some(StopReason::Refusal) => StopClass::Refused,
        Some(StopReason::Other(s)) => {
            let l = s.to_ascii_lowercase();
            if ["incomplete", "length", "max_", "max ", "truncat"]
                .iter()
                .any(|k| l.contains(k))
            {
                StopClass::Truncated
            } else if ["refus", "filter", "safety"].iter().any(|k| l.contains(k)) {
                StopClass::Refused
            } else if ["function_call", "tool_calls", "stop_sequence", "pause_turn", "stop"]
                .iter()
                .any(|k| l == *k)
            {
                StopClass::Normal
            } else {
                StopClass::Unknown(s.clone())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_classification_is_conservative() {
        let c = |s: StopReason| classify_stop(Some(&s));
        assert!(matches!(c(StopReason::EndTurn), StopClass::Normal));
        assert!(matches!(c(StopReason::ToolUse), StopClass::Normal));
        assert!(matches!(c(StopReason::MaxTokens), StopClass::Truncated));
        assert!(matches!(c(StopReason::Refusal), StopClass::Refused));
        assert!(matches!(
            c(StopReason::Other("incomplete".into())),
            StopClass::Truncated
        ));
        assert!(matches!(
            c(StopReason::Other("content_filter".into())),
            StopClass::Refused
        ));
        assert!(matches!(
            c(StopReason::Other("function_call".into())),
            StopClass::Normal
        ));
        assert!(matches!(c(StopReason::Other("weird".into())), StopClass::Unknown(_)));
        assert!(matches!(classify_stop(None), StopClass::Unknown(_)));
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(parse_args("").0, serde_json::json!({}));
        assert!(parse_args("{\"a\":1}").1.is_none());
        assert!(parse_args("[1]").1.is_some());
        assert!(parse_args("{\"a\":").1.is_some());
    }
}
