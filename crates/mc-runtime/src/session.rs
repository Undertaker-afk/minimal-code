//! Session facade for GUI hosts (the GPUI app).
//!
//! Every method except the `async` ones returns immediately and never takes a lock that is held across an await,
//! so they are safe on a UI thread. The agent loop runs on a Tokio runtime the host owns (passed in as a
//! [`Handle`]); the `async` methods only await runtime-agnostic [`tokio::task::JoinHandle`]s, so they can be driven
//! by any executor, including GPUI's.
//!
//! Events come out of one unbounded channel ([`SessionEvents`]); a slow UI never stalls the model stream. The
//! facade forwards the agent's events verbatim. Reasoning stays private: the agent only ever emits the
//! [`AgentEvent::Thinking`] marker and (provider-supplied) summaries, never raw reasoning or opaque blocks, and the
//! front-end decides whether to show summaries.
//!
//! # Conversation controls (PLAN.md §21.5, §22.1.2 item 6)
//!
//! * **Run state.** Every run moves through [`RunState`]; each change is a [`SessionEvent::RunState`]. A session
//!   without an active run is idle. Calls that would make an illegal transition return a typed [`SessionError`].
//! * **Steer** ([`Session::steer`]): guidance for the running turn, delivered at the next safe boundary (right after
//!   the current tool results, or as a follow-up message if the model was about to stop). Steering works while a
//!   tool awaits approval or a question; it is refused once a cancel was requested.
//! * **Questions** ([`Session::answer_question`]): the `ask` tool blocks until the user answers, the run is
//!   cancelled or the session shuts down. A pending question shows as [`RunState::AwaitingInput`]. Headless
//!   agents do not register `ask`.
//! * **Queue** ([`Session::queue`]): follow-up prompts that start, in order, when the current run finishes. They can
//!   be listed, reordered and removed. Cancelling a run, or a run that fails, *holds* the queue: nothing starts until
//!   [`Session::release_queue`]. A resumed session starts held, too. [`Session::queue_inputs`] queues the same
//!   typed attachments as [`Session::submit`]. Paths are stored and re-read when the item starts; pasted images
//!   are stored as the raw bytes that passed the limits, not as base64.
//! * **Resume** ([`Session::resume`]): rebuilds a session from a [`SessionSnapshot`] with the same session, run and
//!   turn IDs. With a [`SessionSnapshotStore`] attached, the session saves a snapshot at every run start and end and
//!   after queue, mode and model changes, from a background task.
//! * **Undo** ([`Session::undo_call`], [`Session::undo_path`]): restores workspace files for one call or one path
//!   through `mc-undo`, then drops those records. Refused while a run is in flight. A conflict leaves every file
//!   and every record as they were.
//! * **Continue** ([`Session::continue_run`]): starts another run after one that stopped (interrupted, over budget,
//!   truncated, needs the user, or an error). A held queue stays held.

use std::{
    collections::VecDeque,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, Weak},
    task::{Context, Poll},
    time::{Duration, Instant},
};

use mc_agent::{Agent, AgentEvent, AgentHandle, AssistantBlock, Entry, FinishReason, RestoredTotals, Transcript};
use mc_attach::{AttachmentError, AttachmentLimits, MediaCaps, UserInput, validate_turn};
use mc_changes::UncommittedChange;

use crate::change_record::ChangeRecord;
use mc_checklist::ChecklistItem;
use mc_llm::ContentBlock;
use mc_tokens::{Usage, cache_hit_ratio};
use tokio::{
    runtime::Handle,
    sync::{
        mpsc::{self, UnboundedReceiver, UnboundedSender, error::TryRecvError},
        oneshot,
    },
    task::JoinHandle,
};

use mc_tools::{RunApproval, RunResolution};

use crate::{
    approval::{ApprovalError, ApprovalId, ApprovalOutcome, ApprovalReply, ApprovalRequest, Approvals},
    checklist::{ChecklistEdit, ChecklistError, ChecklistView, EditOutcome},
    goal::{
        GoalError, GoalFailure, GoalRuntime, GoalSpec, GoalState, GoalStatus, GoalStopReason, Totals, Verdict,
        initial_prompt, verify_result,
    },
    host::{AgentHost, HostConfig},
    patch_target::{PatchResolution, PatchResolver},
    question::{Question, QuestionError, QuestionId, QuestionOutcome, Questions, format_answers},
    snapshot::{
        PendingPrompt, QueueId, QueuedInput, QueuedPrompt, ResumeError, RunRecord, RunState, SNAPSHOT_VERSION,
        SessionId, SessionSnapshot, SessionSnapshotStore, TitleWrite, TranscriptRecord, new_session_id,
    },
    title::{TitleGenerator, title_from_prompt},
};

pub use crate::undo::{ConflictReason, UndoConflict, UndoFailure, UndoReport, UndoneAction, UndoneChange};

/// Identifies one prompt; increases by one per accepted prompt, starting at 1. Stable across resume.
pub type RunId = u64;

/// Detail recorded on a run that was still active when its session's process stopped.
pub const INTERRUPTED_BY_RESTART: &str = "interrupted: the session closed before the run finished";

/// Operator text [`Session::continue_run`] sends when [`Agent::resume`](mc_agent::Agent::resume) cannot re-issue
/// the transcript. The run record uses this label either way.
pub const CONTINUE_TEXT: &str = "Continue.";

/// What the agent may do. Mirrors the CLI's `/plan` and `/build`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Full toolset.
    #[default]
    Build,
    /// Only `read`, `search`, `plan` and `ask`. Edits, writes and shell commands are refused at dispatch.
    Plan,
}

impl Mode {
    pub fn is_plan(self) -> bool {
        self == Self::Plan
    }
}

/// Best-effort explanation of a prompt-cache miss (PLAN.md §21.9).
///
/// The runtime only reports a cause it actually knows. A miss it cannot attribute is `Unknown`; we never
/// silently guess. `None` in [`CacheStats`] means the last request read from cache (or had no input).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheMissCause {
    /// The tool definitions changed between requests (a mode switch that alters the toolset, for example).
    ToolDefinitionsChanged,
    /// The conversation history was replaced or edited (resume/restore from a snapshot).
    HistoryEdited,
    /// Longer than the provider's cache TTL elapsed since the previous request.
    TtlExpired,
    /// The active model changed; caches belong to a model.
    ModelSwitched,
    /// A miss was observed but the runtime has no fact explaining it.
    Unknown,
}

impl CacheMissCause {
    /// Stable lowercase name for clients that do not want to parse `Debug`.
    pub fn label(self) -> &'static str {
        match self {
            Self::ToolDefinitionsChanged => "tool_definitions_changed",
            Self::HistoryEdited => "history_edited",
            Self::TtlExpired => "ttl_expired",
            Self::ModelSwitched => "model_switched",
            Self::Unknown => "unknown",
        }
    }
}

/// Fallback prompt-cache TTL (five minutes) for providers without a known value.
pub const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(5 * 60);

/// Best-effort prompt-cache TTL for a provider id. TTLs are advisory: a hit inside the window is not guaranteed.
pub fn cache_ttl_for(provider: &str) -> Duration {
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai" | "azure" | "tnt-flo" => Duration::from_secs(10 * 60),
        _ => DEFAULT_CACHE_TTL,
    }
}

/// Cache-hit ratios for the last request and for the whole session (PLAN.md §12.5, §21.9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CacheStats {
    /// `cache_read / total_input` for the most recent request; `0.0` when it had no input tokens.
    pub turn_hit_ratio: f64,
    /// `cache_read / total_input` over every request in the session.
    pub session_hit_ratio: f64,
    /// Input-side tokens in the most recent request.
    pub turn_input: u64,
    /// Cache-read tokens in the most recent request.
    pub turn_cache_read: u64,
    /// Input-side tokens over the session.
    pub session_input: u64,
    /// Cache-read tokens over the session.
    pub session_cache_read: u64,
    /// Cause of the last full cache miss; `None` when the last request read from the cache.
    pub last_miss_cause: Option<CacheMissCause>,
}

impl CacheStats {
    fn observe(&mut self, usage: Usage, cause: Option<CacheMissCause>) {
        let input = usage.total_input();
        let read = u64::from(usage.cache_read);
        self.turn_hit_ratio = usage.cache_hit_ratio();
        self.turn_input = input;
        self.turn_cache_read = read;
        self.session_input = self.session_input.saturating_add(input);
        self.session_cache_read = self.session_cache_read.saturating_add(read);
        self.session_hit_ratio = cache_hit_ratio(self.session_cache_read, self.session_input);
        self.last_miss_cause = cause;
    }
}

/// Keeps [`CacheStats`] up to date and attributes misses from facts the runtime has: a model switch, a change to
/// the tool definitions, an edited history, or a gap longer than the provider's TTL.
#[derive(Debug, Default)]
struct CacheTracker {
    stats: CacheStats,
    last_request: Option<Instant>,
    pending_cause: Option<CacheMissCause>,
}

impl CacheTracker {
    fn note_model_switch(&mut self) {
        self.pending_cause = Some(CacheMissCause::ModelSwitched);
    }

    fn note_history_edited(&mut self) {
        self.pending_cause = Some(CacheMissCause::HistoryEdited);
    }

    fn note_tools_changed(&mut self) {
        self.pending_cause = Some(CacheMissCause::ToolDefinitionsChanged);
    }

    fn observe_request(&mut self, usage: Usage, now: Instant, ttl: Duration) {
        let pending = self.pending_cause.take();
        let cause = if usage.cache_read == 0 && usage.total_input() > 0 {
            Some(pending.unwrap_or_else(|| {
                if self
                    .last_request
                    .is_some_and(|at| now.saturating_duration_since(at) > ttl)
                {
                    CacheMissCause::TtlExpired
                } else {
                    CacheMissCause::Unknown
                }
            }))
        } else {
            None
        };
        self.stats.observe(usage, cause);
        self.last_request = Some(now);
    }
}

/// One item of the live stream.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    /// A prompt was accepted and its run is starting. Followed by `RunState { state: Running }`.
    RunStarted {
        run: RunId,
    },
    /// Run `run` entered `state`. A terminal state directly precedes the run's [`AgentEvent::Finished`].
    RunState {
        run: RunId,
        state: RunState,
    },
    /// An event of run `run`. The last one of a run is [`AgentEvent::Finished`]; by the time you see it the session
    /// is idle again, unless a queued follow-up starts next (announced by [`SessionEvent::QueuedPromptStarted`]).
    Agent {
        run: RunId,
        event: AgentEvent,
    },
    /// A `run` command outside the allowlist is waiting for the user. The tool stays blocked until
    /// [`Session::respond_approval`] answers it, the run is cancelled or the session closes (PLAN.md §22.1.2).
    ApprovalRequested(ApprovalRequest),
    /// The request `id` of `run` is settled: answered, or denied because of a cancel, run end or shutdown. Clear
    /// its prompt; any later reply for it is rejected.
    ApprovalResolved {
        run: RunId,
        id: ApprovalId,
        outcome: ApprovalOutcome,
    },
    /// The model asked the user through `ask`. The tool stays blocked until [`Session::answer_question`]
    /// answers it, the run is cancelled or the session closes (PLAN.md §21.2).
    QuestionAsked {
        run: RunId,
        id: QuestionId,
        call_id: String,
        questions: Vec<Question>,
    },
    /// Request `id` of `run` is settled: answered, or cancelled because the run ended or the session shut down.
    /// Clear its prompt. A later answer for it is rejected.
    QuestionResolved {
        run: RunId,
        id: QuestionId,
        outcome: QuestionOutcome,
    },
    /// The follow-up queue changed: the full list, in start order, and whether it is held.
    QueueChanged {
        items: Vec<QueuedPrompt>,
        held: bool,
    },
    /// Queued prompt `id` left the queue and starts as run `run` (its `RunStarted` follows).
    QueuedPromptStarted {
        id: QueueId,
        run: RunId,
    },
    /// Queued prompt `id` was dropped because it could not be submitted when its turn came
    /// (for example a file that disappeared after it was queued). The queue continues with the next item.
    QueueRejected {
        id: QueueId,
        message: String,
    },
    /// A steer accepted for `run` could not be delivered because the run ended first. Restore it to the composer.
    SteerUndelivered {
        run: RunId,
        text: String,
    },
    /// The session was rebuilt from a snapshot. The next run is `last_run + 1`, the next turn `turns + 1`.
    Resumed {
        session_id: SessionId,
        last_run: RunId,
        turns: u32,
    },
    /// The snapshot store rejected snapshot `revision`. The session keeps working; a later save may succeed.
    SnapshotFailed {
        revision: u64,
        message: String,
    },
    ModeChanged(Mode),
    ModelChanged {
        model: String,
    },
    /// The chat was named after its first finished turn (PLAN.md §21.8). `chat_id` is the session id, so hosts
    /// can rename the persisted chat. With no `title` role configured the first prompt line is used and no
    /// provider is called. Generation is detached from the run; this event can arrive after `Finished`.
    ChatTitled {
        chat_id: String,
        title: String,
    },
    /// The uncommitted-change projection changed.
    ///
    /// Emitted immediately after a successful `edit` or `write` [`AgentEvent::ToolResult`], and after
    /// [`Session::undo_call`] / [`Session::undo_path`] restores files. `changes` is the full live projection
    /// in apply order, not only the records of `call_id`: a front-end replaces its change list from this
    /// vector. `call_id` is the tool call that just landed, or the call that was undone. `run` is the run
    /// that executed the tool or, for an undo while the session is idle, the most recent run id (`0` when
    /// no prompt has been accepted). A failed tool and a refused undo emit nothing.
    ChangesUpdated {
        run: RunId,
        call_id: String,
        changes: Vec<UncommittedChange>,
    },
    /// The session checklist changed. `items` is the full list for the UI, in display order.
    ///
    /// This event is not written into the model transcript. The model sees the one-line `plan` tool
    /// result, or one system note listing only the rows a user edit changed.
    ChecklistChanged {
        revision: u64,
        items: Vec<ChecklistItem>,
    },
    /// A subagent task changed (PLAN.md §21.3). Each [`TaskEvent::Record`] is one durable history row; the latest
    /// row of a `task_id` is its state. Task events are not tied to a run and may arrive while the session is idle.
    Task {
        task_id: String,
        event: crate::tasks::TaskEvent,
    },
    /// A streaming `edit` preview resolved against the snapshot store (B11 follow-up).
    ///
    /// Sent right after the [`AgentEvent::PatchPreview`] it explains, once per `[path#TAG]` header (`lines` is
    /// `None`) and once per op line after it (`lines` holds the current text the op covers). Only hex tags
    /// produce it; `#NEW`, missing and placeholder tags do not. Unknown, stale and out-of-workspace tags arrive
    /// as typed [`TargetState`]s. The model never sees this event.
    PatchResolved {
        run: RunId,
        call_id: String,
        resolution: PatchResolution,
    },
    /// The goal changed (PLAN.md §21.6): started, verified, or ended. `goal` is the full status, so a front-end
    /// replaces its goal row from it. Not tied to one run: the event that ends a goal arrives before the
    /// terminal [`SessionEvent::RunState`] and `Finished` of the run that ended it, and a verify result arrives
    /// before the next iteration's [`SessionEvent::RunStarted`]. A resumed session sends the stored goal once,
    /// right after [`SessionEvent::Resumed`].
    GoalChanged {
        goal: GoalStatus,
    },
    /// The session was closed; no further events follow (except possibly the tail of an in-flight run when the
    /// session was dropped rather than [`Session::shutdown`]).
    Closed,
}

/// Why a facade call was refused. Refused calls change nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionError {
    /// A prompt is in flight; wait for [`AgentEvent::Finished`], [`Session::cancel`] it or [`Session::queue`] a
    /// follow-up.
    Busy,
    /// The session was shut down.
    Closed,
    /// Unknown model, missing credentials, budget without price, ...
    Model(String),
    /// Steer or cancel while no run is active.
    NotRunning,
    /// Steer after a cancel was requested for the active run.
    Cancelling,
    /// An empty or whitespace-only steer or queued prompt.
    EmptyInput,
    /// No queued prompt has this ID (it may have started or been removed).
    QueueItemNotFound(QueueId),
    /// A queue position past the end.
    QueueIndexOutOfRange { index: usize, len: usize },
    /// The active run cannot move from `from` to `to` (e.g. a second cancel).
    InvalidTransition { from: RunState, to: RunState },
    /// A text/file/image attachment was rejected by validation (limit or missing capability). Nothing was sent.
    Attachment(AttachmentError),
    /// Idle, but there is no stopped run to continue: the session is fresh, or the last run finished with
    /// [`FinishReason::Done`] or [`FinishReason::Refused`].
    NothingToContinue,
}

impl From<AttachmentError> for SessionError {
    fn from(error: AttachmentError) -> Self {
        Self::Attachment(error)
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("a prompt is already running; wait for it to finish or cancel it"),
            Self::Closed => f.write_str("the session is closed"),
            Self::Model(message) => f.write_str(message),
            Self::NotRunning => f.write_str("no run is active"),
            Self::Cancelling => f.write_str("the run is being cancelled"),
            Self::EmptyInput => f.write_str("the message is empty"),
            Self::QueueItemNotFound(id) => write!(f, "queued prompt {id} is not in the queue"),
            Self::QueueIndexOutOfRange { index, len } => {
                write!(f, "queue position {index} is out of range (the queue has {len} items)")
            }
            Self::InvalidTransition { from, to } => write!(f, "a {from} run cannot become {to}"),
            Self::Attachment(error) => write!(f, "invalid attachment: {error}"),
            Self::NothingToContinue => f.write_str("there is no stopped run to continue"),
        }
    }
}

impl std::error::Error for SessionError {}

/// Point-in-time view for status bars. Totals are refreshed when a run ends.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub session_id: SessionId,
    pub model: String,
    pub mode: Mode,
    /// The prompt currently in flight, if any.
    pub running: Option<RunId>,
    /// State of the run in flight; `None` while idle.
    pub run_state: Option<RunState>,
    /// Requests issued in this session.
    pub turns: u32,
    pub usage: Usage,
    pub usd: f64,
    /// Cache-hit ratios for the last request and the session, plus the last best-effort miss cause.
    pub cache: CacheStats,
    /// Queued follow-ups.
    pub queued: usize,
    pub queue_held: bool,
    pub closed: bool,
    /// Why the last finished run stopped. `None` before the first finish, and on a snapshot that predates
    /// the field. [`Session::continue_run`] is allowed when this is interrupted, over budget, truncated,
    /// needs the user, or an error.
    pub last_finish: Option<FinishReason>,
}

/// How [`Session::open_with`] identifies and persists the session.
#[derive(Clone, Default)]
pub struct SessionOptions {
    /// Stable session ID (for example the host's chat ID). Generated when `None`.
    pub id: Option<SessionId>,
    /// Where snapshots go. Without one, [`Session::snapshot`] still works on demand.
    pub store: Option<Arc<dyn SessionSnapshotStore>>,
    /// Overrides the optional `title` role model from [`HostConfig::title_model`](crate::HostConfig::title_model).
    /// `None` uses the configured role (or the local fallback when there is none).
    pub title_generator: Option<Arc<dyn TitleGenerator>>,
}

/// Receiving end of the live stream. Poll it from a UI tick with [`try_recv`](Self::try_recv) /
/// [`drain`](Self::drain), or await [`recv`](Self::recv) from a task.
pub struct SessionEvents {
    rx: UnboundedReceiver<SessionEvent>,
}

impl SessionEvents {
    /// Never blocks. `Empty` = nothing yet, `Disconnected` = the session is gone and the queue is drained.
    pub fn try_recv(&mut self) -> Result<SessionEvent, TryRecvError> {
        self.rx.try_recv()
    }

    /// Takes everything queued right now (possibly nothing). Never blocks.
    pub fn drain(&mut self) -> Vec<SessionEvent> {
        std::iter::from_fn(|| self.rx.try_recv().ok()).collect()
    }

    /// Waits for the next event; `None` once the session is gone and the queue is drained.
    pub async fn recv(&mut self) -> Option<SessionEvent> {
        self.rx.recv().await
    }

    /// Poll form of [`recv`](Self::recv) for hosts that drive their own futures.
    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<SessionEvent>> {
        self.rx.poll_recv(cx)
    }
}

/// The state of the active run, shared with the approval and question registries. A pending approval
/// shows as [`RunState::AwaitingApproval`]. A pending question, with no approval waiting, shows as
/// [`RunState::AwaitingInput`]. Lock order: session state → approvals or questions → tracker. The
/// tracker never calls out except to send events, which it does under its lock so state events cannot
/// be reordered.
pub(crate) struct RunTracker {
    events: UnboundedSender<SessionEvent>,
    active: Mutex<Option<ActiveRun>>,
    /// Called (without blocking) when the set of pending prompts changes, so a snapshot can record it.
    on_prompts: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

struct ActiveRun {
    run: RunId,
    state: RunState,
    approvals: usize,
    questions: usize,
}

impl RunTracker {
    pub(crate) fn new(events: UnboundedSender<SessionEvent>) -> Self {
        Self {
            events,
            active: Mutex::new(None),
            on_prompts: OnceLock::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<ActiveRun>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, active: &mut Option<ActiveRun>, run: RunId, state: RunState) {
        let (approvals, questions) = active
            .as_ref()
            .filter(|current| current.run == run)
            .map(|current| (current.approvals, current.questions))
            .unwrap_or((0, 0));
        *active = Some(ActiveRun {
            run,
            state,
            approvals,
            questions,
        });
        let _ = self.events.send(SessionEvent::RunState { run, state });
    }

    fn current(&self) -> Option<(RunId, RunState)> {
        self.lock().as_ref().map(|active| (active.run, active.state))
    }

    fn start(&self, run: RunId) {
        let mut active = self.lock();
        self.set(&mut active, run, RunState::Running);
    }

    /// Moves the active run `run` to `to` if that is legal.
    fn transition(&self, run: RunId, to: RunState) -> Result<(), SessionError> {
        let mut active = self.lock();
        match active.as_ref().map(|current| (current.run, current.state)) {
            Some((current, from)) if current == run => {
                if !from.can_become(to) {
                    return Err(SessionError::InvalidTransition { from, to });
                }
                self.set(&mut active, run, to);
                Ok(())
            }
            _ => Err(SessionError::NotRunning),
        }
    }

    /// The approval registry reports how many requests of `run` are pending.
    pub(crate) fn approvals_pending(&self, run: RunId, pending: usize) {
        self.note_wait(run, true, pending);
    }

    /// The question registry reports how many requests of `run` are pending.
    pub(crate) fn questions_pending(&self, run: RunId, pending: usize) {
        self.note_wait(run, false, pending);
    }

    /// Approvals take the waiting state when both a command and a question are pending.
    fn note_wait(&self, run: RunId, approvals: bool, pending: usize) {
        let mut guard = self.lock();
        let Some(active) = guard.as_mut() else {
            return;
        };
        if active.run != run || active.state == RunState::Cancelling || active.state.is_terminal() {
            return;
        }
        let changed = if approvals {
            std::mem::replace(&mut active.approvals, pending) != pending
        } else {
            std::mem::replace(&mut active.questions, pending) != pending
        };
        if changed && let Some(hook) = self.on_prompts.get() {
            hook();
        }
        let next = if active.approvals > 0 {
            RunState::AwaitingApproval
        } else if active.questions > 0 {
            RunState::AwaitingInput
        } else {
            RunState::Running
        };
        if active.state != next && active.state.can_become(next) {
            active.state = next;
            let _ = self.events.send(SessionEvent::RunState { run, state: next });
        }
    }

    /// Ends run `run` in the terminal state `to`; the session is idle afterwards.
    fn finish(&self, run: RunId, to: RunState) {
        let mut active = self.lock();
        if active.as_ref().is_some_and(|current| current.run == run) {
            let _ = self.events.send(SessionEvent::RunState { run, state: to });
            *active = None;
        }
    }
}

/// What a run starts from. Private seam: other input kinds add a variant and a match arm in [`run_task`].
enum RunInput {
    Text(String),
    /// A validated turn: text plus file contents in one text block, then images as content blocks.
    Blocks {
        blocks: Vec<ContentBlock>,
        label: String,
    },
    /// Re-issue the transcript with [`Agent::resume`](mc_agent::Agent::resume). No new user message.
    Resume,
}

impl RunInput {
    /// The text recorded as the run's prompt.
    fn label(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Blocks { label, .. } => label,
            Self::Resume => CONTINUE_TEXT,
        }
    }
}

fn media_caps(s: &State) -> MediaCaps {
    MediaCaps {
        model: s.model.clone(),
        vision: s.vision,
    }
}

fn queued_inputs_have_content(inputs: &[UserInput]) -> bool {
    inputs.iter().any(|input| match input {
        UserInput::Text(text) => !text.trim().is_empty(),
        UserInput::File { .. } | UserInput::Image { .. } | UserInput::ImageBytes { .. } => true,
    })
}

fn submission_label(inputs: &[UserInput]) -> String {
    let label = inputs
        .iter()
        .map(|input| match input {
            UserInput::Text(text) => text.clone(),
            UserInput::File { path } => format!("[file: {path}]"),
            UserInput::Image { path } => format!("[image: {path}]"),
            UserInput::ImageBytes { name, .. } => format!("[image: {name}]"),
        })
        .collect::<Vec<_>>()
        .join(" ");
    label.chars().take(240).collect()
}

fn queued_from_user(input: &UserInput) -> QueuedInput {
    match input {
        UserInput::Text(text) => QueuedInput::Text { text: text.clone() },
        UserInput::File { path } => QueuedInput::File { path: path.clone() },
        UserInput::Image { path } => QueuedInput::Image { path: path.clone() },
        UserInput::ImageBytes { name, bytes } => QueuedInput::ImageBytes {
            name: name.clone(),
            bytes: bytes.clone(),
        },
    }
}

fn user_from_queued(input: &QueuedInput) -> UserInput {
    match input {
        QueuedInput::Text { text } => UserInput::Text(text.clone()),
        QueuedInput::File { path } => UserInput::File { path: path.clone() },
        QueuedInput::Image { path } => UserInput::Image { path: path.clone() },
        QueuedInput::ImageBytes { name, bytes } => UserInput::ImageBytes {
            name: name.clone(),
            bytes: bytes.clone(),
        },
    }
}

/// Shared by [`Session::submit_with_limits`] and by the start of a queued attachment.
fn prepare_submission(
    root: &Path,
    inputs: &[UserInput],
    limits: &AttachmentLimits,
    caps: &MediaCaps,
) -> Result<RunInput, SessionError> {
    let validated = validate_turn(root, inputs, limits, caps)?;
    let mut blocks = Vec::with_capacity(1 + validated.images.len());
    blocks.push(ContentBlock::Text(validated.text));
    for image in validated.images {
        blocks.push(ContentBlock::Image {
            media_type: image.media_type,
            data: image.data,
        });
    }
    Ok(RunInput::Blocks {
        blocks,
        label: submission_label(inputs),
    })
}

fn prepare_queued(root: &Path, s: &State, item: &QueuedPrompt) -> Result<RunInput, SessionError> {
    let inputs: Vec<UserInput> = item.inputs.iter().map(user_from_queued).collect();
    let mut prepared = prepare_submission(root, &inputs, &AttachmentLimits::default(), &media_caps(s))?;
    if let RunInput::Blocks { label, .. } = &mut prepared {
        *label = item.text.clone();
    }
    Ok(prepared)
}

enum SaveMsg {
    Save(Box<SessionSnapshot>),
    Flush(oneshot::Sender<()>),
}

struct State {
    /// `Some` while idle; moved into the run task while a prompt is in flight.
    agent: Option<Agent>,
    running: Option<RunId>,
    task: Option<JoinHandle<()>>,
    /// Highest run ID issued.
    next_run: RunId,
    /// A cancel was requested for this run; it holds the queue when the run ends.
    cancel_requested: Option<RunId>,
    /// The run whose restored prompt was just answered; its prompt is not requeued when the new run starts.
    continuing: Option<RunId>,
    mode: Mode,
    model: String,
    turns: u32,
    usage: Usage,
    usd: f64,
    /// Live cache ratios and the cause of the last miss; updated from `AgentEvent::Usage`.
    cache: CacheTracker,
    closed: bool,
    /// Vision capability of `model`, cached so a queue can be validated while the agent is in a run.
    vision: bool,
    queue: VecDeque<QueuedPrompt>,
    queue_held: bool,
    next_queue_id: QueueId,
    runs: Vec<RunRecord>,
    /// Committed transcript (up to the last finished run).
    transcript: Vec<TranscriptRecord>,
    /// True once the first turn has been named (or a resumed session already had turns).
    title_done: bool,
    /// Finish reason of the last run that emitted [`AgentEvent::Finished`].
    last_finish: Option<FinishReason>,
    /// The current or last goal (PLAN.md §21.6). Its iterations are ordinary runs marked by [`GoalRuntime`].
    goal: Option<GoalRuntime>,
    revision: u64,
    saver: Option<UnboundedSender<SaveMsg>>,
}

struct Shared {
    id: SessionId,
    host: Arc<AgentHost>,
    handle: AgentHandle,
    rt: Handle,
    events: UnboundedSender<SessionEvent>,
    /// Optional `title` role; `None` still emits a local fallback title event.
    title_generator: Option<Arc<dyn TitleGenerator>>,
    /// Where an automatic title is stored (the same store snapshots go to), if the session has one.
    title_store: Option<Arc<dyn SessionSnapshotStore>>,
    approvals: Arc<Approvals>,
    questions: Arc<Questions>,
    tracker: Arc<RunTracker>,
    /// Whether commands the allowlist does not cover are put to the user (`approve_commands`). The goal's verify
    /// command follows the same rule as the `run` tool.
    prompts: bool,
    state: Mutex<State>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, event: SessionEvent) {
        // A dropped receiver just means nobody is watching.
        let _ = self.events.send(event);
    }

    fn queue_changed(&self, s: &State) {
        self.send(SessionEvent::QueueChanged {
            items: s.queue.iter().cloned().collect(),
            held: s.queue_held,
        });
    }

    /// Cancels run `run`. The agent only honours a cancel once its loop has begun, so a cancel that races the
    /// start of the run is retried until the run is cancelled or over; it can never hit a later run.
    fn cancel_run(self: &Arc<Self>, run: RunId) {
        self.handle.cancel();
        if self.handle.is_running() {
            return;
        }
        let shared = Arc::clone(self);
        self.rt.spawn(async move {
            loop {
                if shared.lock().running != Some(run) {
                    return;
                }
                if shared.handle.is_running() {
                    shared.handle.cancel();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
    }

    /// Hands `text` to run `run`'s agent. The agent accepts steers only once its loop has begun, so a steer that
    /// races the start of the run is retried; one that outlives the run is reported as undelivered. Checked under
    /// the session lock, so it can never reach a later run.
    fn deliver_steer(self: &Arc<Self>, run: RunId, text: String) {
        let shared = Arc::clone(self);
        self.rt.spawn(async move {
            loop {
                {
                    let s = shared.lock();
                    if s.running != Some(run) {
                        drop(s);
                        shared.send(SessionEvent::SteerUndelivered { run, text });
                        return;
                    }
                    if shared.handle.steer(text.clone()) {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
    }

    /// Starts a run. Must be called with the state lock held: the task cannot finish (it needs the lock) before
    /// its handle is stored.
    fn start_locked(
        self: &Arc<Self>,
        s: &mut State,
        input: RunInput,
        queued: Option<QueueId>,
    ) -> Result<RunId, SessionError> {
        if s.closed {
            return Err(SessionError::Closed);
        }
        if s.running.is_some() {
            return Err(SessionError::Busy);
        }
        let agent = s.agent.take().ok_or(SessionError::Busy)?;
        s.next_run += 1;
        let run = s.next_run;
        s.running = Some(run);
        s.runs.push(RunRecord {
            run,
            prompt: input.label().to_owned(),
            state: RunState::Running,
            detail: None,
            finish: None,
        });
        self.dismiss_restored(s);
        self.approvals.begin_run(run);
        self.questions.begin_run(run);
        if let Some(id) = queued {
            self.send(SessionEvent::QueuedPromptStarted { id, run });
        }
        self.send(SessionEvent::RunStarted { run });
        self.tracker.start(run);
        s.task = Some(self.rt.spawn(run_task(Arc::clone(self), agent, input, run)));
        self.save_locked(s);
        Ok(run)
    }

    /// A new run makes every still-open restored prompt stale. Its original prompt goes back to the front of the
    /// queue, unless the new run is the continuation of that very run.
    fn dismiss_restored(&self, s: &mut State) {
        let continuing = s.continuing.take();
        let mut runs = self.approvals.cancel_restored();
        runs.extend(self.questions.cancel_restored());
        runs.sort_unstable();
        runs.dedup();
        let mut requeued = false;
        for run in runs.into_iter().filter(|run| Some(*run) != continuing) {
            let Some(prompt) = s.runs.iter().find(|r| r.run == run).map(|r| r.prompt.clone()) else {
                continue;
            };
            s.next_queue_id += 1;
            let id = s.next_queue_id;
            s.queue.push_front(QueuedPrompt {
                id,
                text: prompt,
                inputs: Vec::new(),
            });
            requeued = true;
        }
        if requeued {
            self.queue_changed(s);
        }
    }

    /// Starts the first queued prompt if the session is idle and the queue is not held.
    ///
    /// An item with attachments is submitted through the same validator as [`Session::submit`].
    /// A failure removes that item, emits [`SessionEvent::QueueRejected`] and tries the next one.
    /// Text-only items (the result of [`Session::queue`]) stay on the plain text path.
    fn start_next_locked(self: &Arc<Self>, s: &mut State) -> Option<RunId> {
        loop {
            if s.queue_held || s.running.is_some() || s.closed {
                return None;
            }
            let item = s.queue.pop_front()?;
            self.queue_changed(s);
            let input = if item.inputs.is_empty() {
                RunInput::Text(item.text.clone())
            } else {
                match prepare_queued(self.host.root(), s, &item) {
                    Ok(input) => input,
                    Err(error) => {
                        self.send(SessionEvent::QueueRejected {
                            id: item.id,
                            message: error.to_string(),
                        });
                        self.save_locked(s);
                        continue;
                    }
                }
            };
            match self.start_locked(s, input, Some(item.id)) {
                Ok(run) => return Some(run),
                Err(_) => {
                    s.queue.push_front(item);
                    self.queue_changed(s);
                    return None;
                }
            }
        }
    }

    /// Starts the next goal iteration with `prompt`. `false` (and the goal ended) when it cannot start.
    fn continue_goal_locked(self: &Arc<Self>, s: &mut State, prompt: String) -> bool {
        if s.closed || !s.goal.as_ref().is_some_and(|g| g.status.state.is_running()) {
            return false;
        }
        match self.start_locked(s, RunInput::Text(prompt), None) {
            Ok(run) => {
                if let Some(goal) = s.goal.as_mut() {
                    goal.begin_iteration(run);
                    let status = goal.status.clone();
                    self.send(SessionEvent::GoalChanged { goal: status });
                }
                self.save_locked(s);
                true
            }
            Err(error) => {
                if let Some(goal) = s.goal.as_mut() {
                    goal.finish(GoalState::Failed {
                        reason: GoalFailure::StartFailed(error.to_string()),
                    });
                    let status = goal.status.clone();
                    self.send(SessionEvent::GoalChanged { goal: status });
                }
                false
            }
        }
    }

    fn pending_prompts(&self) -> Vec<PendingPrompt> {
        let mut prompts = self.approvals.pending_prompts();
        prompts.extend(self.questions.pending_prompts());
        prompts
    }

    fn snapshot_locked(&self, s: &State) -> SessionSnapshot {
        let mut runs = s.runs.clone();
        if let Some((run, state)) = self.tracker.current()
            && let Some(record) = runs.last_mut().filter(|r| r.run == run)
        {
            record.state = state;
        }
        SessionSnapshot {
            version: SNAPSHOT_VERSION,
            session_id: self.id.clone(),
            revision: s.revision,
            workspace: self.host.root().to_path_buf(),
            model: s.model.clone(),
            mode: s.mode,
            turns: s.turns,
            usage: s.usage,
            usd: s.usd,
            last_run: s.next_run,
            runs,
            transcript: s.transcript.clone(),
            queue: s.queue.iter().cloned().collect(),
            queue_held: s.queue_held,
            next_queue_id: s.next_queue_id,
            last_finish: s.last_finish.clone(),
            goal: s.goal.as_ref().map(|g| g.status.clone()),
            checklist: self.host.checklist().to_snapshot(),
            pending_prompts: self.pending_prompts(),
            changes: self.host.uncommitted_changes().iter().map(ChangeRecord::from).collect(),
            tasks: self.host.tasks().to_snapshot(),
        }
    }

    /// Queues a snapshot for the store (if any) under a new revision.
    fn save_locked(&self, s: &mut State) {
        if s.saver.is_none() {
            return;
        }
        s.revision += 1;
        let snapshot = Box::new(self.snapshot_locked(s));
        if let Some(saver) = &s.saver {
            let _ = saver.send(SaveMsg::Save(snapshot));
        }
    }
}

/// Writes snapshots in order on the blocking pool, coalescing bursts to the newest one.
fn spawn_saver(
    rt: &Handle,
    store: Arc<dyn SessionSnapshotStore>,
    events: UnboundedSender<SessionEvent>,
) -> UnboundedSender<SaveMsg> {
    let (tx, mut rx) = mpsc::unbounded_channel::<SaveMsg>();
    let write = move |snapshot: Option<Box<SessionSnapshot>>| {
        let store = Arc::clone(&store);
        let events = events.clone();
        async move {
            let Some(snapshot) = snapshot else { return };
            let revision = snapshot.revision;
            let message = match tokio::task::spawn_blocking(move || store.save_snapshot(&snapshot)).await {
                Ok(Ok(())) => return,
                Ok(Err(e)) => e.to_string(),
                Err(e) => format!("snapshot store panicked: {e}"),
            };
            let _ = events.send(SessionEvent::SnapshotFailed { revision, message });
        }
    };
    rt.spawn(async move {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(more) = rx.try_recv() {
                batch.push(more);
            }
            let mut latest = None;
            for msg in batch {
                match msg {
                    SaveMsg::Save(snapshot) => latest = Some(snapshot),
                    SaveMsg::Flush(ack) => {
                        write(latest.take()).await;
                        let _ = ack.send(());
                    }
                }
            }
            write(latest).await;
        }
    });
    tx
}

/// Session state carried into [`Session::from_parts`]: fresh for `open`, restored for `resume`.
struct Init {
    id: SessionId,
    store: Option<Arc<dyn SessionSnapshotStore>>,
    title_generator: Option<Arc<dyn TitleGenerator>>,
    title_done: bool,
    mode: Mode,
    next_run: RunId,
    runs: Vec<RunRecord>,
    transcript: Vec<TranscriptRecord>,
    queue: VecDeque<QueuedPrompt>,
    queue_held: bool,
    next_queue_id: QueueId,
    last_finish: Option<FinishReason>,
    goal: Option<GoalStatus>,
    revision: u64,
}

impl Init {
    fn fresh(options: SessionOptions) -> Result<Self, String> {
        let id = options.id.unwrap_or_else(new_session_id);
        if id.trim().is_empty() {
            return Err("the session id is empty".into());
        }
        Ok(Self {
            id,
            store: options.store,
            title_generator: options.title_generator,
            title_done: false,
            mode: Mode::Build,
            next_run: 0,
            runs: Vec::new(),
            transcript: Vec::new(),
            queue: VecDeque::new(),
            queue_held: false,
            next_queue_id: 0,
            last_finish: None,
            goal: None,
            revision: 0,
        })
    }
}

/// The parts every constructor needs before the agent is built.
struct Channel {
    events: UnboundedSender<SessionEvent>,
    rx: UnboundedReceiver<SessionEvent>,
    approvals: Arc<Approvals>,
    questions: Arc<Questions>,
    tracker: Arc<RunTracker>,
    /// The `run` policy to build the agent with (`None` keeps the allowlist-only behaviour).
    policy: Option<Arc<dyn RunApproval>>,
    /// The `ask` responder. Always present for a session; headless agents pass `None` instead.
    ask: Option<Arc<dyn crate::question::AskResponder>>,
}

/// A live agent session on one workspace: one prompt in flight, steer, queue, cancel, mode and model controls,
/// snapshots and resume.
///
/// Dropping the last clone cancels any run and closes the session; prefer [`Session::shutdown`] to also wait for the run to
/// unwind and for pending snapshots to be written.
///
/// `Session` is a cheap handle: clones share one session, and only dropping the last clone closes it.
/// [`Session::shutdown`] works from any clone and closes it for all of them.
#[derive(Clone)]
pub struct Session {
    shared: Arc<Shared>,
    _guard: Arc<CloseGuard>,
}

/// Owned by every clone of a [`Session`] through one `Arc`; its drop (the last clone going away) closes the session.
struct CloseGuard {
    shared: Arc<Shared>,
}

impl Session {
    /// Opens a workspace: loads instructions, builds the provider and tools and the agent, all on the runtime's
    /// blocking pool, so the caller's thread never blocks. Returns the session and its event stream.
    pub async fn open(config: HostConfig, rt: Handle) -> Result<(Self, SessionEvents), String> {
        Self::open_with(config, rt, SessionOptions::default()).await
    }

    /// Like [`open`](Self::open) with an explicit session ID and/or snapshot store. With a store, the empty
    /// session is saved right away.
    pub async fn open_with(
        config: HostConfig,
        rt: Handle,
        options: SessionOptions,
    ) -> Result<(Self, SessionEvents), String> {
        let init = Init::fresh(options)?;
        let channel = Self::channel(&config);
        let policy = channel.policy.clone();
        let ask = channel.ask.clone();
        let (host, agent) = rt
            .spawn_blocking(move || {
                let host = AgentHost::new(config)?;
                let agent = host.build_agent_with_ask(policy, ask)?;
                Ok::<_, String>((host, agent))
            })
            .await
            .map_err(|e| format!("open workspace: {e}"))??;
        Ok(Self::from_parts(host, agent, rt, channel, init))
    }

    /// Blocking variant of [`open`](Self::open) for hosts that open before their UI starts.
    pub fn open_blocking(config: HostConfig, rt: Handle) -> Result<(Self, SessionEvents), String> {
        let init = Init::fresh(SessionOptions::default())?;
        let channel = Self::channel(&config);
        let host = AgentHost::new(config)?;
        let agent = host.build_agent_with_ask(channel.policy.clone(), channel.ask.clone())?;
        Ok(Self::from_parts(host, agent, rt, channel, init))
    }

    /// Rebuilds a session from `snapshot` on the workspace in `config`, keeping its session ID, run and turn
    /// counters, transcript, mode, model and queue. The model comes from the snapshot, not from `config.model`.
    ///
    /// The queue comes back held. A run that was still active when the snapshot was taken is recorded as
    /// [`RunState::Failed`] ([`INTERRUPTED_BY_RESTART`]) and its prompt goes back to the front of the queue. Emits
    /// [`SessionEvent::Resumed`] (and [`SessionEvent::QueueChanged`] when the queue is not empty).
    ///
    /// Note that the first request after resume rewrites a cold prompt cache (PLAN.md §21.8).
    pub async fn resume(
        mut config: HostConfig,
        rt: Handle,
        snapshot: SessionSnapshot,
        store: Option<Arc<dyn SessionSnapshotStore>>,
    ) -> Result<(Self, SessionEvents), ResumeError> {
        snapshot.validate()?;
        let changes = snapshot
            .changes
            .iter()
            .map(ChangeRecord::decode)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| ResumeError::InvalidSnapshot(error.to_string()))?;
        if !same_workspace(&snapshot.workspace, &config.root) {
            return Err(ResumeError::WorkspaceMismatch {
                snapshot: snapshot.workspace,
                config: config.root,
            });
        }
        config
            .registry
            .require(&snapshot.model)
            .map_err(|e| ResumeError::Model(e.to_string()))?;
        config.model = snapshot.model.clone();
        let transcript = Transcript::from_records(snapshot.transcript.iter().map(|r| (r.turn, r.entry.clone())))
            .map_err(ResumeError::InvalidSnapshot)?;

        let channel = Self::channel(&config);
        let policy = channel.policy.clone();
        let ask = channel.ask.clone();
        let (host, mut agent) = rt
            .spawn_blocking(move || {
                let host = AgentHost::new(config)?;
                let agent = host.build_agent_with_ask(policy, ask)?;
                Ok::<_, String>((host, agent))
            })
            .await
            .map_err(|e| ResumeError::Open(format!("open workspace: {e}")))?
            .map_err(ResumeError::Open)?;
        agent
            .restore(
                transcript,
                RestoredTotals {
                    turns: snapshot.turns,
                    usage: snapshot.usage,
                    usd: snapshot.usd,
                },
            )
            .map_err(|e| ResumeError::InvalidSnapshot(e.to_string()))?;
        agent.set_plan_mode(snapshot.mode.is_plan());
        host.install_changes(changes);
        host.tasks().install(snapshot.tasks.clone());
        host.checklist()
            .install(&snapshot.checklist)
            .map_err(|error| ResumeError::InvalidSnapshot(error.to_string()))?;
        for note in host.checklist().pending_notes() {
            agent.push_system_note(note);
        }

        let goal = snapshot.goal.clone();
        let SessionSnapshot {
            session_id,
            revision,
            mode,
            turns,
            last_run,
            mut runs,
            transcript,
            queue,
            mut next_queue_id,
            last_finish,
            pending_prompts,
            ..
        } = snapshot;
        let last_finish = last_finish.or_else(|| runs.iter().rev().find_map(|run| run.finish.clone()));
        let mut queue: VecDeque<QueuedPrompt> = queue.into();
        // Prompts only count when they belong to the run the process stopped in (still open, or already marked
        // interrupted by an earlier resume that was not answered).
        let prompts: Vec<PendingPrompt> = match runs.last() {
            Some(last)
                if !last.state.is_terminal()
                    || (last.state == RunState::Failed && last.detail.as_deref() == Some(INTERRUPTED_BY_RESTART)) =>
            {
                pending_prompts.into_iter().filter(|p| p.run() == last.run).collect()
            }
            _ => Vec::new(),
        };
        if let Some(last) = runs.last_mut()
            && !last.state.is_terminal()
        {
            last.state = RunState::Failed;
            last.detail = Some(INTERRUPTED_BY_RESTART.into());
            // With a prompt to answer, the answer continues the run; the prompt is requeued only if it goes stale.
            if prompts.is_empty() {
                next_queue_id += 1;
                queue.push_front(QueuedPrompt {
                    id: next_queue_id,
                    text: last.prompt.clone(),
                    inputs: Vec::new(),
                });
            }
        }
        let init = Init {
            id: session_id.clone(),
            store,
            title_generator: None,
            title_done: turns > 0,
            mode,
            next_run: last_run,
            runs,
            transcript,
            queue,
            queue_held: true,
            next_queue_id,
            last_finish,
            goal,
            revision,
        };
        let (session, events) = Self::from_parts(host, agent, rt, channel, init);
        {
            let mut s = session.shared.lock();
            // The transcript was replaced from the snapshot, so the next request rewrites a cold cache.
            s.cache.note_history_edited();
        }
        session.shared.send(SessionEvent::Resumed {
            session_id,
            last_run,
            turns,
        });
        {
            // A goal that was running comes back stopped (`GoalStopReason::Restart`); it is never restarted here.
            let s = session.shared.lock();
            if let Some(goal) = s.goal.as_ref() {
                let status = goal.status.clone();
                session.shared.send(SessionEvent::GoalChanged { goal: status });
            }
        }
        let restored = session.shared.host.uncommitted_changes();
        if let Some(last) = restored.last() {
            session.shared.send(SessionEvent::ChangesUpdated {
                run: last_run,
                call_id: last.call_id.clone(),
                changes: restored,
            });
        }
        {
            let s = session.shared.lock();
            if !s.queue.is_empty() {
                session.shared.queue_changed(&s);
            }
        }
        for prompt in prompts {
            match prompt {
                PendingPrompt::Question {
                    run,
                    id,
                    call_id,
                    questions,
                } => session.shared.questions.restore(run, id, call_id, questions),
                PendingPrompt::Approval {
                    run,
                    id,
                    call_id,
                    command,
                    cwd,
                    reason,
                } => session.shared.approvals.restore(run, id, call_id, command, cwd, reason),
            }
        }
        Ok((session, events))
    }

    /// Loads snapshot `session_id` from `store` (on the blocking pool) and [`resume`](Self::resume)s it with the
    /// same store attached.
    pub async fn resume_from_store(
        config: HostConfig,
        rt: Handle,
        store: Arc<dyn SessionSnapshotStore>,
        session_id: &str,
    ) -> Result<(Self, SessionEvents), ResumeError> {
        let id = session_id.to_owned();
        let loader = Arc::clone(&store);
        let snapshot = rt
            .spawn_blocking(move || loader.load_snapshot(&id))
            .await
            .map_err(|e| ResumeError::Open(format!("load snapshot: {e}")))??
            .ok_or_else(|| ResumeError::NotFound(session_id.to_owned()))?;
        Self::resume(config, rt, snapshot, Some(store)).await
    }

    fn channel(config: &HostConfig) -> Channel {
        let (events, rx) = mpsc::unbounded_channel();
        let tracker = Arc::new(RunTracker::new(events.clone()));
        let approvals = Arc::new(Approvals::new(
            events.clone(),
            config.run_commands.clone(),
            Arc::clone(&tracker),
            config.project_grants.clone(),
        ));
        if let Some(sandbox) = &config.sandbox {
            // Unknown hosts of sandboxed commands become network approvals of this session.
            sandbox.set_asker(Arc::new(crate::approval::NetworkApprover::new(
                Arc::clone(&approvals),
                config.root.clone(),
            )));
        }
        let questions = Arc::new(Questions::new(events.clone(), Arc::clone(&tracker)));
        let policy = config
            .approve_commands
            .then(|| Arc::clone(&approvals) as Arc<dyn RunApproval>);
        let ask = Some(Arc::clone(&questions) as Arc<dyn crate::question::AskResponder>);
        Channel {
            events,
            rx,
            approvals,
            questions,
            tracker,
            policy,
            ask,
        }
    }

    fn from_parts(
        host: AgentHost,
        mut agent: Agent,
        rt: Handle,
        channel: Channel,
        init: Init,
    ) -> (Self, SessionEvents) {
        agent.set_plan_mode(init.mode.is_plan());
        let vision = agent.supports_vision();
        let title_store = init.store.clone();
        let saver = init.store.map(|store| spawn_saver(&rt, store, channel.events.clone()));
        let title_generator = init.title_generator.or_else(|| host.title_generator());
        let state = State {
            model: agent.config().model.clone(),
            vision,
            usage: agent.usage(),
            usd: agent.spent_usd(),
            cache: CacheTracker::default(),
            turns: agent.turns(),
            agent: Some(agent),
            running: None,
            task: None,
            next_run: init.next_run,
            cancel_requested: None,
            continuing: None,
            mode: init.mode,
            closed: false,
            queue: init.queue,
            queue_held: init.queue_held,
            next_queue_id: init.next_queue_id,
            runs: init.runs,
            transcript: init.transcript,
            title_done: init.title_done,
            last_finish: init.last_finish,
            goal: init.goal.map(GoalRuntime::restored),
            revision: init.revision,
            saver,
        };
        let handle = state.agent.as_ref().map(Agent::handle).expect("agent just stored");
        let shared = Arc::new(Shared {
            id: init.id,
            host: Arc::new(host),
            handle,
            rt,
            events: channel.events,
            title_generator,
            title_store,
            approvals: channel.approvals,
            questions: channel.questions,
            tracker: channel.tracker,
            prompts: channel.policy.is_some(),
            state: Mutex::new(state),
        });
        shared
            .host
            .tasks()
            .bind(&shared.id, shared.events.clone(), &shared.host, shared.rt.clone());
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        let rt = shared.rt.clone();
        {
            let weak = weak.clone();
            let rt = rt.clone();
            shared.host.tasks().set_on_change(Box::new(move || {
                let weak = weak.clone();
                rt.spawn(async move {
                    if let Some(shared) = weak.upgrade() {
                        let mut s = shared.lock();
                        if !s.closed {
                            shared.save_locked(&mut s);
                        }
                    }
                });
            }));
        }
        let _ = shared.tracker.on_prompts.set(Box::new(move || {
            let weak = weak.clone();
            rt.spawn(async move {
                if let Some(shared) = weak.upgrade() {
                    let mut s = shared.lock();
                    if !s.closed {
                        shared.save_locked(&mut s);
                    }
                }
            });
        }));
        {
            let mut s = shared.lock();
            shared.save_locked(&mut s);
        }
        let guard = Arc::new(CloseGuard {
            shared: Arc::clone(&shared),
        });
        (Self { shared, _guard: guard }, SessionEvents { rx: channel.rx })
    }

    /// Starts a read-only subagent task (`explore` or `review`) and returns its id. Its history rows arrive as
    /// [`SessionEvent::Task`]. Works while a run is active or the session is idle; a closed session refuses.
    pub fn start_task(&self, request: crate::tasks::TaskStart) -> Result<String, crate::tasks::TaskError> {
        if self.shared.lock().closed {
            return Err(crate::tasks::TaskError::Unavailable);
        }
        self.shared.host.tasks().start(request)
    }

    /// Cancels a running task. `Ok(false)` when it had already ended; idempotent.
    pub fn cancel_task(&self, id: &str) -> Result<bool, crate::tasks::TaskError> {
        self.shared.host.tasks().cancel(id)
    }

    /// Every task of this session in start order, each with its latest history row and report.
    pub fn tasks(&self) -> Vec<crate::tasks::TaskSummary> {
        self.shared.host.tasks().list().unwrap_or_default()
    }

    /// The history rows of one task, oldest first.
    pub fn task_history(&self, id: &str) -> Result<Vec<mc_task_history::HistoryRecord>, crate::tasks::TaskError> {
        self.shared.host.tasks().history(id)
    }

    /// Sends `text` to a running task. It reaches the child through its mailbox at its next turn boundary.
    pub fn steer_task(&self, id: &str, text: &str) -> Result<(), crate::tasks::TaskError> {
        if self.shared.lock().closed {
            return Err(crate::tasks::TaskError::Unavailable);
        }
        self.shared.host.tasks().steer(id, text)
    }

    /// Applies a finished `implement` task: its net changes go into the session workspace and the change log
    /// (call id `apply-<task id>`), so [`undo_call`](Self::undo_call) takes them back. Nothing merges on its own.
    ///
    /// Like undo, it waits while a prompt is in flight ([`TaskError::RunInFlight`](crate::TaskError::RunInFlight)).
    /// The event stream carries [`SessionEvent::ChangesUpdated`] with the new projection.
    pub fn apply_task(&self, id: &str) -> Result<crate::tasks::ApplyReport, crate::tasks::TaskError> {
        let mut guard = self.shared.lock();
        if guard.closed {
            return Err(crate::tasks::TaskError::Unavailable);
        }
        if guard.running.is_some() {
            return Err(crate::tasks::TaskError::RunInFlight);
        }
        let run = guard.next_run;
        let report = self.shared.host.tasks().apply(id, &self.shared.host)?;
        self.shared.send(SessionEvent::ChangesUpdated {
            run,
            call_id: report.call_id.clone(),
            changes: self.shared.host.uncommitted_changes(),
        });
        self.shared.save_locked(&mut guard);
        Ok(report)
    }

    /// Removes an `implement` task's workspace and drops its unapplied changes. Works after the session closed.
    pub fn discard_task(&self, id: &str) -> Result<(), crate::tasks::TaskError> {
        self.shared.host.tasks().discard(id)
    }

    /// Workspaces kept on disk whose result was not applied yet, as `(task id, workspace)`.
    pub fn kept_task_workspaces(&self) -> Vec<(String, crate::tasks::TaskWorkspace)> {
        self.shared.host.tasks().kept_workspaces()
    }

    /// The task board, for waiting on a task from async code.
    pub fn task_board(&self) -> Arc<crate::tasks::TaskBoard> {
        Arc::clone(self.shared.host.tasks())
    }

    /// Opens the repository-scoped local Git integration service for this session's root (PLAN.md §21.3.2).
    pub fn git_service(&self) -> Result<mc_git::GitService, mc_git::Error> {
        mc_git::GitService::open(self.shared.host.root())
    }

    /// Inspects a completed task's immutable `base` and `head` commits.
    pub fn inspect_git_task(&self, task: &mc_git::CompletedTask) -> Result<mc_git::TaskInspection, mc_git::Error> {
        self.git_service()?.inspect_task(task)
    }

    /// Prepares an integration candidate in a separate worktree without touching the target ref.
    pub fn prepare_git_candidate(&self, request: mc_git::PrepareRequest) -> Result<mc_git::Candidate, mc_git::Error> {
        if self.shared.lock().closed {
            return Err(mc_git::Error::InvalidRequest("session is closed".to_owned()));
        }
        self.git_service()?.prepare(request)
    }

    /// Resumes conflict resolution in a candidate's integration worktree and transitions to `Prepared` once clean.
    pub fn resolve_git_conflict(&self, operation: &mc_git::OperationId) -> Result<mc_git::Candidate, mc_git::Error> {
        if self.shared.lock().closed {
            return Err(mc_git::Error::InvalidRequest("session is closed".to_owned()));
        }
        self.git_service()?.resolve(operation)
    }

    /// Records explicit approval bound to a prepared candidate, its inputs, and the expected target tip.
    pub fn approve_git_candidate(&self, approval: &mc_git::Approval) -> Result<mc_git::Candidate, mc_git::Error> {
        if self.shared.lock().closed {
            return Err(mc_git::Error::InvalidRequest("session is closed".to_owned()));
        }
        self.git_service()?.approve(approval)
    }

    /// Promotes an approved candidate to its target branch. Refuses while a prompt run is in flight.
    pub fn promote_git_candidate(&self, approval: &mc_git::Approval) -> Result<mc_git::Promotion, mc_git::Error> {
        {
            let guard = self.shared.lock();
            if guard.closed {
                return Err(mc_git::Error::InvalidRequest("session is closed".to_owned()));
            }
            if guard.running.is_some() {
                return Err(mc_git::Error::InvalidRequest(
                    "a prompt is in flight; promote waits until it finishes".to_owned(),
                ));
            }
        }
        self.git_service()?.promote(approval)
    }

    /// Reconciles an integration operation's journal against live refs and worktrees without applying commits.
    pub fn recover_git_operation(&self, operation: &mc_git::OperationId) -> Result<mc_git::Recovery, mc_git::Error> {
        self.git_service()?.recover(operation)
    }

    /// Aborts a clean, unpromoted integration candidate without touching the target or task branch.
    pub fn abort_git_operation(&self, operation: &mc_git::OperationId) -> Result<mc_git::AbortReport, mc_git::Error> {
        self.git_service()?.abort(operation)
    }

    /// Stable ID of this session; the key for [`SessionSnapshotStore::load_snapshot`].
    pub fn id(&self) -> &str {
        &self.shared.id
    }

    /// The workspace root this session operates on.
    pub fn root(&self) -> &std::path::Path {
        self.shared.host.root()
    }

    /// Successful `edit` and `write` effects since the session opened, in apply order.
    ///
    /// Failed calls and `run` are absent. The patch on each record is bounded; `before`
    /// and `after` are the exact bytes `mc-undo` restores.
    pub fn uncommitted_changes(&self) -> Vec<UncommittedChange> {
        self.shared.host.uncommitted_changes()
    }

    /// Drops one call from [`uncommitted_changes`](Self::uncommitted_changes).
    /// Does not read or write workspace files.
    ///
    /// This is not undo. [`undo_call`](Self::undo_call) restores the files and only then drops the record.
    pub fn rollback_uncommitted(&self, call_id: &str) -> Vec<UncommittedChange> {
        let removed = self.shared.host.rollback_uncommitted(call_id);
        if !removed.is_empty() {
            self.save_changes();
        }
        removed
    }

    /// Queues a snapshot after the change log moved outside a run, so the stored log matches.
    fn save_changes(&self) {
        let mut s = self.shared.lock();
        if !s.closed {
            self.shared.save_locked(&mut s);
        }
    }

    /// Drops one path from a call in the projection. Does not read or write workspace files.
    ///
    /// This is not undo. [`undo_path`](Self::undo_path) restores that file and only then drops its record.
    pub fn rollback_uncommitted_path(&self, call_id: &str, relative_path: &str) -> Option<UncommittedChange> {
        let removed = self.shared.host.rollback_uncommitted_path(call_id, relative_path);
        if removed.is_some() {
            self.save_changes();
        }
        removed
    }

    /// Restores every file of `call_id` to its pre-edit bytes, then drops that call's records.
    ///
    /// Refused with [`UndoFailure::RunInFlight`] while a prompt is running, and with
    /// [`UndoFailure::Conflict`] when any selected file on disk no longer matches the recorded
    /// post-edit bytes. A conflict restores nothing and leaves the projection unchanged.
    /// The call performs workspace file IO on the caller thread and holds the session lock until
    /// it returns, so a new prompt cannot start underneath it.
    ///
    /// On success the event stream carries [`SessionEvent::ChangesUpdated`] with the projection
    /// that remains. `run` on that event is the most recent run id.
    pub fn undo_call(&self, call_id: &str) -> Result<UndoReport, UndoFailure> {
        self.undo(call_id, None)
    }

    /// Restores the one file of `call_id` whose old or new path is `relative_path`.
    ///
    /// `relative_path` is workspace-relative. `\` and `/` name the same record. Other files of the
    /// call stay on disk and in the projection. The conflict and in-flight rules match
    /// [`undo_call`](Self::undo_call): a conflict names `path` and restores nothing.
    pub fn undo_path(&self, call_id: &str, relative_path: &str) -> Result<UndoReport, UndoFailure> {
        self.undo(call_id, Some(relative_path))
    }

    fn undo(&self, call_id: &str, path: Option<&str>) -> Result<UndoReport, UndoFailure> {
        // Held across the restore. Dropping it at the last statement keeps a prompt from starting
        // while files are in motion (a guard's lifetime would otherwise end at its last read).
        let mut guard = self.shared.lock();
        if guard.closed {
            return Err(UndoFailure::Closed);
        }
        if let Some(run) = guard.running {
            return Err(UndoFailure::RunInFlight { run });
        }
        let run = guard.next_run;
        let report = self.shared.host.undo_recorded(call_id, path)?;
        self.shared.send(SessionEvent::ChangesUpdated {
            run,
            call_id: call_id.to_owned(),
            changes: self.shared.host.uncommitted_changes(),
        });
        self.shared.save_locked(&mut guard);
        drop(guard);
        Ok(report)
    }

    /// The session checklist: revision and the full row list. Safe while a run is active.
    pub fn checklist(&self) -> ChecklistView {
        self.shared.host.checklist().view()
    }

    /// Apply one user edit if `expected_revision` is current. A stale revision changes nothing.
    ///
    /// Returns the new revision. On success the event stream carries [`SessionEvent::ChecklistChanged`]
    /// with the full list. When rows actually changed, the next model request gets one system note
    /// naming only those rows. Works while a run is active.
    pub fn edit_checklist(&self, op: ChecklistEdit, expected_revision: u64) -> Result<u64, ChecklistError> {
        let mut state = self.shared.lock();
        if state.closed {
            return Err(ChecklistError::Closed);
        }
        let EditOutcome { revision, items, note } = self.shared.host.checklist().edit(expected_revision, op)?;
        if let Some(note) = note {
            if let Some(agent) = state.agent.as_mut() {
                agent.push_system_note(note);
            } else {
                self.shared.handle.queue_system_note(note);
            }
        }
        self.shared.send(SessionEvent::ChecklistChanged { revision, items });
        self.shared.save_locked(&mut state);
        Ok(revision)
    }

    /// Every configured model id, sorted.
    pub fn models(&self) -> Vec<String> {
        self.shared.host.model_ids()
    }

    /// Current model, mode, run state, queue and usage totals.
    pub fn info(&self) -> SessionInfo {
        let s = self.shared.lock();
        SessionInfo {
            session_id: self.shared.id.clone(),
            model: s.model.clone(),
            mode: s.mode,
            running: s.running,
            run_state: self.shared.tracker.current().map(|(_, state)| state),
            turns: s.turns,
            usage: s.usage,
            usd: s.usd,
            cache: s.cache.stats,
            queued: s.queue.len(),
            queue_held: s.queue_held,
            closed: s.closed,
            last_finish: s.last_finish.clone(),
        }
    }

    /// The last committed boundary: the transcript up to the last finished run, every run (the active one with its
    /// live state), the queue, model, mode and totals. Works with or without a store.
    pub fn snapshot(&self) -> SessionSnapshot {
        let s = self.shared.lock();
        self.shared.snapshot_locked(&s)
    }

    /// Waits until every snapshot queued so far has been handed to the store. Returns at once without a store.
    pub async fn flush_snapshots(&self) {
        let ack = {
            let s = self.shared.lock();
            let Some(saver) = &s.saver else { return };
            let (ack, done) = oneshot::channel();
            if saver.send(SaveMsg::Flush(ack)).is_err() {
                return;
            }
            done
        };
        let _ = ack.await;
    }

    /// Starts a prompt. Returns at once; follow it through the event stream. Refused with [`SessionError::Busy`]
    /// while another prompt is in flight (use [`queue`](Self::queue) for follow-ups). The text is sent as written
    /// (no `@file` expansion). A held queue stays held.
    pub fn prompt(&self, text: impl Into<String>) -> Result<RunId, SessionError> {
        self.start(RunInput::Text(text.into()))
    }

    /// Continues the last stopped run. Returns at once; follow the new run through the event stream.
    ///
    /// Allowed only while idle, and only when that run's [`FinishReason`] is [`Interrupted`](FinishReason::Interrupted),
    /// [`Budget`](FinishReason::Budget), [`Truncated`](FinishReason::Truncated), [`NeedsUser`](FinishReason::NeedsUser)
    /// or [`Error`](FinishReason::Error) — the same set as the desktop `can_resume`. A fresh session, a run that
    /// finished with [`Done`](FinishReason::Done) or [`Refused`](FinishReason::Refused), returns
    /// [`SessionError::NothingToContinue`]. A run that is still active returns [`SessionError::Busy`].
    ///
    /// When the transcript does not end on an assistant message, the new run calls
    /// [`Agent::resume`](mc_agent::Agent::resume) and does not append a user message (the case after a provider
    /// error or a stop that left tool results or the original prompt as the tail). Otherwise it starts like
    /// [`prompt`](Self::prompt) with the operator text [`CONTINUE_TEXT`] (`"Continue."`):
    /// [`Agent::resume`](mc_agent::Agent::resume) refuses a transcript that ends on an assistant message, which is
    /// how an interrupted reply usually ends.
    /// Either way the run record's prompt is [`CONTINUE_TEXT`]. A held queue stays held.
    ///
    /// The reason is stored on the session and on the snapshot (`last_finish`, plus [`RunRecord::finish`]).
    /// Snapshots written before the field load as "nothing to continue". A process restart still requeues a run
    /// that was in flight; that path does not invent a finish reason.
    pub fn continue_run(&self) -> Result<RunId, SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        if s.running.is_some() || s.agent.is_none() {
            return Err(SessionError::Busy);
        }
        if !s.last_finish.as_ref().is_some_and(finish_can_continue) {
            return Err(SessionError::NothingToContinue);
        }
        let input = if s.agent.as_ref().is_some_and(transcript_can_resume) {
            RunInput::Resume
        } else {
            RunInput::Text(CONTINUE_TEXT.to_owned())
        };
        self.shared.start_locked(&mut s, input, None)
    }

    /// Starts goal mode (PLAN.md §21.6): runs the goal as a prompt, then loops (verify command, result back to the
    /// model, next run) until verify exits 0, a hard budget is spent, the no-progress guard fires, or the goal is
    /// stopped. The runtime ends the loop, never the model. Returns the first run; follow the goal through
    /// [`SessionEvent::GoalChanged`] and [`Session::goal`].
    ///
    /// The verify command goes through the `run` approval path: with `approve_commands` the user is asked, and an
    /// answer of deny ends the goal as [`GoalFailure::VerifyDenied`]; without it the command must be on the exact
    /// `run_commands` allowlist. Output fed back to the model is `[verify failed: exit N]` plus a bounded tail.
    ///
    /// Interplay: the session stays busy for the whole goal (no idle gap between iterations), so `prompt` and
    /// `continue_run` return [`SessionError::Busy`]. [`steer`](Self::steer) reaches the current iteration.
    /// [`queue`](Self::queue)d prompts wait and start when the goal ends (unless the queue is held). A cancel ends
    /// the goal as [`GoalStopReason::Cancelled`] and holds the queue like any cancel. A goal that ended is never
    /// resumed by [`continue_run`](Self::continue_run), which only continues the stopped run; start a new goal.
    /// Refused in Plan mode, while a run is in flight and on invalid input, each with a typed [`GoalError`].
    pub fn start_goal(&self, spec: GoalSpec) -> Result<RunId, GoalError> {
        spec.validate()?;
        let mut s = self.shared.lock();
        if s.closed {
            return Err(GoalError::Closed);
        }
        if s.mode.is_plan() {
            return Err(GoalError::PlanMode);
        }
        if s.running.is_some() || s.agent.is_none() {
            return Err(GoalError::Busy);
        }
        let usage = s.usage;
        let goal = GoalRuntime::new(&spec, Totals::new(s.turns, usage, s.usd));
        let prompt = initial_prompt(&goal.status);
        let previous = s.goal.replace(goal);
        match self.shared.start_locked(&mut s, RunInput::Text(prompt), None) {
            Ok(run) => {
                let goal = s.goal.as_mut().expect("goal was just stored");
                goal.begin_iteration(run);
                let status = goal.status.clone();
                self.shared.send(SessionEvent::GoalChanged { goal: status });
                self.shared.save_locked(&mut s);
                Ok(run)
            }
            Err(error) => {
                s.goal = previous;
                Err(match error {
                    SessionError::Closed => GoalError::Closed,
                    _ => GoalError::Busy,
                })
            }
        }
    }

    /// Stops the running goal: it becomes [`GoalStopReason::User`], and the run or verify command in flight is
    /// cancelled (the queue is held, as for [`cancel`](Self::cancel)). Returns the stopped status.
    /// [`GoalError::NotRunning`] when there is no running goal.
    pub fn stop_goal(&self) -> Result<GoalStatus, GoalError> {
        let status = {
            let mut s = self.shared.lock();
            if s.closed && s.running.is_none() {
                return Err(GoalError::Closed);
            }
            let Some(goal) = s.goal.as_mut().filter(|g| g.status.state.is_running()) else {
                return Err(GoalError::NotRunning);
            };
            goal.finish(GoalState::Stopped {
                reason: GoalStopReason::User,
            });
            let status = goal.status.clone();
            self.shared.send(SessionEvent::GoalChanged { goal: status.clone() });
            self.shared.save_locked(&mut s);
            status
        };
        // A goal only runs inside a run, so this cancels the agent turn or ends the verify step.
        let _ = self.try_cancel();
        Ok(status)
    }

    /// The current or last goal, if any. Survives resume (a goal that was running is stopped with
    /// [`GoalStopReason::Restart`]).
    pub fn goal(&self) -> Option<GoalStatus> {
        self.shared.lock().goal.as_ref().map(|g| g.status.clone())
    }

    /// Validates and submits a typed user turn: plain text, workspace file references and images, in order.
    /// Files are resolved through the `mc-fs` path policy; images are sniffed from magic bytes. Every configured
    /// limit is enforced before dispatch with a typed [`AttachmentError`], and images are refused up front when
    /// the current model lacks vision. Returns at once; follow the run through the event stream.
    ///
    /// Uses [`AttachmentLimits::default`]. Text is sent as written (no `@file` expansion).
    pub fn submit(&self, inputs: Vec<UserInput>) -> Result<RunId, SessionError> {
        self.submit_with_limits(inputs, AttachmentLimits::default())
    }

    /// Like [`submit`](Self::submit) with explicit resource limits.
    pub fn submit_with_limits(&self, inputs: Vec<UserInput>, limits: AttachmentLimits) -> Result<RunId, SessionError> {
        let caps = self.caps_for_submit()?;
        let prepared = prepare_submission(self.root(), &inputs, &limits, &caps)?;
        self.start(prepared)
    }

    fn start(&self, input: RunInput) -> Result<RunId, SessionError> {
        let mut s = self.shared.lock();
        self.shared.start_locked(&mut s, input, None)
    }

    /// Steers the active run: `text` reaches the model at the next safe boundary, right after the current tool
    /// results (or as a follow-up message if the model was about to stop), without a wasted turn. Works while a
    /// tool awaits approval or a question. The delivery shows up as [`AgentEvent::UserMessage`] with
    /// [`InjectKind::Steer`](mc_agent::InjectKind::Steer); a steer the run never delivered comes back in the
    /// run's [`RunSummary::undelivered`](mc_agent::RunSummary::undelivered) or as
    /// [`SessionEvent::SteerUndelivered`].
    ///
    /// Errors: [`SessionError::EmptyInput`], [`SessionError::Closed`], [`SessionError::NotRunning`] while idle and
    /// [`SessionError::Cancelling`] after a cancel.
    pub fn steer(&self, text: impl Into<String>) -> Result<RunId, SessionError> {
        let text = text.into();
        if text.trim().is_empty() {
            return Err(SessionError::EmptyInput);
        }
        let s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        let Some((run, state)) = self.shared.tracker.current() else {
            return Err(SessionError::NotRunning);
        };
        if state == RunState::Cancelling {
            return Err(SessionError::Cancelling);
        }
        if !self.shared.handle.steer(text.clone()) {
            // The run's loop has not begun yet.
            drop(s);
            self.shared.deliver_steer(run, text);
        }
        Ok(run)
    }

    /// Interrupts the prompt in flight: the stream stops, running tools are dropped and the transcript stays
    /// valid. Returns `false` (and does nothing) when idle; `true` when a run is active, including one that is
    /// already cancelling. The run still ends with `Finished(Interrupted)`. See [`try_cancel`](Self::try_cancel).
    pub fn cancel(&self) -> bool {
        match self.try_cancel() {
            Ok(_) => true,
            Err(SessionError::InvalidTransition { .. }) => true,
            Err(_) => false,
        }
    }

    /// Like [`cancel`](Self::cancel) with a typed answer: the cancelled run, [`SessionError::NotRunning`] while
    /// idle, or [`SessionError::InvalidTransition`] when a cancel is already under way. Queued follow-ups stay in
    /// the queue but are held: nothing starts until [`release_queue`](Self::release_queue).
    pub fn try_cancel(&self) -> Result<RunId, SessionError> {
        let run = {
            let mut s = self.shared.lock();
            if s.closed && s.running.is_none() {
                return Err(SessionError::Closed);
            }
            let Some((run, _)) = self.shared.tracker.current() else {
                return Err(SessionError::NotRunning);
            };
            self.shared.tracker.transition(run, RunState::Cancelling)?;
            s.cancel_requested = Some(run);
            self.shared.save_locked(&mut s);
            run
        };
        self.shared.cancel_run(run);
        self.shared.approvals.cancel_run(run);
        self.shared.questions.cancel_run(run);
        Ok(run)
    }

    /// The sandbox of this session: mode, honest [`Guarantee`](crate::Guarantee) (`jailed` or `rules_only`) and the
    /// network policy. `None` for hosts built without settings (CLI, TUI), which run every command unsandboxed.
    pub fn sandbox(&self) -> Option<Arc<crate::sandbox::SandboxControl>> {
        self.shared.host.sandbox().cloned()
    }

    /// Overrides the sandbox mode for this session only (`None` restores the saved setting). A no-op without a
    /// sandbox. Applies from the next command.
    pub fn set_sandbox_mode(&self, mode: Option<mc_settings::SandboxMode>) {
        if let Some(sandbox) = self.shared.host.sandbox() {
            sandbox.set_session_mode(mode);
        }
    }

    /// Answers the pending approval `approval` of `run` (from [`SessionEvent::ApprovalRequested`]). The first
    /// reply wins: a repeat is [`ApprovalError::AlreadyAnswered`]; one that is late, names another run or follows a
    /// cancel is [`ApprovalError::Stale`]. A blank edit or a failed project save leaves the request pending.
    ///
    /// [`ApprovalDecision`](crate::ApprovalDecision) still works and means allow or deny once.
    /// [`Remember::Project`](crate::Remember::Project) writes the user settings file before returning; that write
    /// is local and the call does not wait on the model. Rejected replies do not run a command.
    pub fn respond_approval(
        &self,
        run: RunId,
        approval: ApprovalId,
        reply: impl Into<ApprovalReply>,
    ) -> Result<(), ApprovalError> {
        let reply = reply.into();
        let mut s = self.shared.lock();
        let Some(done) = self.shared.approvals.respond_restored(run, approval, reply.clone())? else {
            drop(s);
            return self.shared.approvals.respond(run, approval, reply);
        };
        let prompt = restored_prompt_text(&s, done.run);
        let verdict = match &done.resolution {
            RunResolution::Allow { command, .. } if *command == done.requested => {
                format!("The user approved it. Run `{command}` with the run tool now; it needs no further approval.")
            }
            RunResolution::Allow { command, .. } => format!(
                "The user approved it but edited it. Run `{command}` instead with the run tool now; it needs no further approval."
            ),
            RunResolution::Deny => {
                "The user denied it. Do not run it; take another approach or explain what is blocked.".into()
            }
        };
        let text = format!(
            "{prompt}\n\n[The session restarted while this command waited for the user's approval: `{}`. {verdict}]",
            done.requested
        );
        self.continue_after_restore(&mut s, done.run, prompt, text)
            .map_err(|_| ApprovalError::Stale)
    }

    /// Starts the run that continues `run` after its restored prompt was answered.
    fn continue_after_restore(
        &self,
        s: &mut State,
        run: RunId,
        label: String,
        text: String,
    ) -> Result<(), SessionError> {
        s.continuing = Some(run);
        let started = self.shared.start_locked(
            s,
            RunInput::Blocks {
                blocks: vec![ContentBlock::Text(text)],
                label,
            },
            None,
        );
        s.continuing = None;
        started.map(|_| ())
    }

    /// Answers question `id` from [`SessionEvent::QuestionAsked`].
    ///
    /// `answers` has one string per question, in order. A question with options must be answered with one of
    /// those strings. A question without options takes any non-empty text. The tool then returns one compact
    /// line, for example `1: yes · 2: keep wrapper`.
    ///
    /// The first valid answer wins. A repeat is [`QuestionError::AlreadyAnswered`]. An answer that is late or
    /// follows a cancel or shutdown is [`QuestionError::Stale`]. The wrong number of answers, an empty answer,
    /// or an option that was not offered leaves the request pending. An id that was never issued is
    /// [`QuestionError::Unknown`].
    pub fn answer_question(&self, id: QuestionId, answers: Vec<String>) -> Result<(), QuestionError> {
        let mut s = self.shared.lock();
        let Some(done) = self.shared.questions.answer_restored(id, &answers)? else {
            drop(s);
            return self.shared.questions.answer(id, answers);
        };
        let prompt = restored_prompt_text(&s, done.run);
        let asked = done
            .questions
            .iter()
            .enumerate()
            .map(|(i, q)| format!("{}. {}", i + 1, q.text))
            .collect::<Vec<_>>()
            .join(" ");
        let text = format!(
            "{prompt}\n\n[The session restarted while you waited for the user. You asked: {asked} The user answered: {}. Continue with these answers; do not ask again.]",
            format_answers(&done.answers)
        );
        self.continue_after_restore(&mut s, done.run, prompt, text)
            .map_err(|_| QuestionError::Stale)
    }

    /// Exact commands remembered with [`Remember::Session`](crate::Remember::Session) or
    /// [`Remember::Project`](crate::Remember::Project) during this session, in insertion order.
    pub fn session_allowlist(&self) -> Vec<String> {
        self.shared.approvals.session_allowlist()
    }

    /// Remove one entry from [`session_allowlist`](Self::session_allowlist). `false` when it was not there.
    ///
    /// Does not change the persisted project allowlist. The next identical command asks again.
    pub fn remove_session_allowance(&self, command: &str) -> bool {
        self.shared.approvals.remove_session_allowance(command)
    }

    /// Remove `command` from the user project allowlist and from this session's auto-allow set.
    pub fn forget_project_command(&self, command: &str) -> Result<bool, ApprovalError> {
        self.shared.approvals.forget_project_command(command)
    }

    // ---- queue ----------------------------------------------------------------------------------------------

    /// Queues a follow-up prompt. While a run is active (or the queue is held) it waits; it starts automatically,
    /// in queue order, when the current run finishes. When the session is idle and the queue is not held it starts
    /// at once. Either way its start is announced by [`SessionEvent::QueuedPromptStarted`].
    pub fn queue(&self, text: impl Into<String>) -> Result<QueueId, SessionError> {
        let text = text.into();
        if text.trim().is_empty() {
            return Err(SessionError::EmptyInput);
        }
        self.enqueue(text, Vec::new())
    }

    /// Queues a follow-up made of the same [`UserInput`] values as [`submit`](Self::submit).
    ///
    /// Validation uses [`AttachmentLimits::default`] and the current model's vision capability,
    /// on the same path as [`submit_with_limits`](Self::submit). A typed [`SessionError::Attachment`]
    /// means nothing was queued. File and image paths are stored as workspace references and read
    /// again when the item starts. [`UserInput::ImageBytes`] is stored as the raw bytes that passed
    /// the limit, not as base64. Text-only [`queue`](Self::queue) is unchanged and stores no inputs.
    pub fn queue_inputs(&self, inputs: Vec<UserInput>) -> Result<QueueId, SessionError> {
        self.queue_inputs_with_limits(inputs, AttachmentLimits::default())
    }

    /// Like [`queue_inputs`](Self::queue_inputs) with explicit resource limits.
    pub fn queue_inputs_with_limits(
        &self,
        inputs: Vec<UserInput>,
        limits: AttachmentLimits,
    ) -> Result<QueueId, SessionError> {
        if !queued_inputs_have_content(&inputs) {
            return Err(SessionError::EmptyInput);
        }
        let caps = self.caps_for_queue()?;
        // Validate before the queue changes. Failure leaves the queue untouched.
        prepare_submission(self.root(), &inputs, &limits, &caps)?;
        let stored: Vec<QueuedInput> = inputs.iter().map(queued_from_user).collect();
        let text = submission_label(&inputs);
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        if s.model != caps.model || s.vision != caps.vision {
            let caps = MediaCaps {
                model: s.model.clone(),
                vision: s.vision,
            };
            prepare_submission(self.root(), &inputs, &limits, &caps)?;
        }
        self.enqueue_locked(&mut s, text, stored)
    }

    /// Vision of the idle agent. A prompt already in flight is [`SessionError::Busy`], matching [`submit`].
    fn caps_for_submit(&self) -> Result<MediaCaps, SessionError> {
        let s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        if s.agent.is_none() {
            return Err(SessionError::Busy);
        }
        Ok(media_caps(&s))
    }

    /// Vision cached on the session, including while a run holds the agent.
    fn caps_for_queue(&self) -> Result<MediaCaps, SessionError> {
        let s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        Ok(media_caps(&s))
    }

    fn enqueue(&self, text: String, inputs: Vec<QueuedInput>) -> Result<QueueId, SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        self.enqueue_locked(&mut s, text, inputs)
    }

    fn enqueue_locked(&self, s: &mut State, text: String, inputs: Vec<QueuedInput>) -> Result<QueueId, SessionError> {
        s.next_queue_id += 1;
        let id = s.next_queue_id;
        s.queue.push_back(QueuedPrompt { id, text, inputs });
        if self.shared.start_next_locked(s).is_none() {
            self.shared.queue_changed(s);
            self.shared.save_locked(s);
        }
        Ok(id)
    }

    /// Queued follow-ups in start order.
    pub fn queued(&self) -> Vec<QueuedPrompt> {
        self.shared.lock().queue.iter().cloned().collect()
    }

    /// Moves queued prompt `id` to position `index` (0 = next to start).
    pub fn move_queued(&self, id: QueueId, index: usize) -> Result<(), SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        let from = s
            .queue
            .iter()
            .position(|q| q.id == id)
            .ok_or(SessionError::QueueItemNotFound(id))?;
        let len = s.queue.len();
        if index >= len {
            return Err(SessionError::QueueIndexOutOfRange { index, len });
        }
        if from != index
            && let Some(item) = s.queue.remove(from)
        {
            s.queue.insert(index, item);
            self.shared.queue_changed(&s);
            self.shared.save_locked(&mut s);
        }
        Ok(())
    }

    /// Removes queued prompt `id` and returns it (e.g. to put it back in the composer).
    pub fn remove_queued(&self, id: QueueId) -> Result<QueuedPrompt, SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        let at = s
            .queue
            .iter()
            .position(|q| q.id == id)
            .ok_or(SessionError::QueueItemNotFound(id))?;
        let item = s.queue.remove(at).ok_or(SessionError::QueueItemNotFound(id))?;
        self.shared.queue_changed(&s);
        self.shared.save_locked(&mut s);
        Ok(item)
    }

    /// Empties the queue and returns what was in it.
    pub fn clear_queue(&self) -> Vec<QueuedPrompt> {
        let mut s = self.shared.lock();
        if s.queue.is_empty() || s.closed {
            return Vec::new();
        }
        let items: Vec<QueuedPrompt> = s.queue.drain(..).collect();
        self.shared.queue_changed(&s);
        self.shared.save_locked(&mut s);
        items
    }

    /// Stops queued prompts from starting until [`release_queue`](Self::release_queue).
    pub fn hold_queue(&self) -> Result<(), SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        if !s.queue_held {
            s.queue_held = true;
            self.shared.queue_changed(&s);
            self.shared.save_locked(&mut s);
        }
        Ok(())
    }

    /// Lets queued prompts start again. When the session is idle, the first one starts at once and its run is
    /// returned.
    pub fn release_queue(&self) -> Result<Option<RunId>, SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        if s.queue_held {
            s.queue_held = false;
            self.shared.queue_changed(&s);
        }
        let started = self.shared.start_next_locked(&mut s);
        if started.is_none() {
            self.shared.save_locked(&mut s);
        }
        Ok(started)
    }

    // ---- mode and model -------------------------------------------------------------------------------------

    /// Switches between Build and Plan. Only while idle, like the CLI.
    pub fn set_mode(&self, mode: Mode) -> Result<(), SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        let tools_changed = {
            let agent = s.agent.as_mut().ok_or(SessionError::Busy)?;
            let before = agent.tools_fingerprint();
            agent.set_plan_mode(mode.is_plan());
            agent.tools_fingerprint() != before
        };
        if tools_changed {
            s.cache.note_tools_changed();
        }
        if s.mode != mode {
            s.mode = mode;
            self.shared.send(SessionEvent::ModeChanged(mode));
            self.shared.save_locked(&mut s);
        }
        Ok(())
    }

    /// Switches model, keeping the conversation, usage and budget. Only while idle. Provider setup runs on the
    /// blocking pool; an error leaves the previous model in place.
    pub async fn set_model(&self, id: &str) -> Result<(), SessionError> {
        let current = {
            let s = self.shared.lock();
            Self::check_idle(&s)?;
            s.model.clone()
        };
        let host = Arc::clone(&self.shared.host);
        let id = id.to_owned();
        let prepared = {
            let id = id.clone();
            self.shared
                .rt
                .spawn_blocking(move || host.prepare_switch(&current, &id))
                .await
                .map_err(|e| SessionError::Model(format!("switch model: {e}")))?
                .map_err(SessionError::Model)?
        };
        let Some(switch) = prepared else {
            return Ok(());
        };
        let mut s = self.shared.lock();
        Self::check_idle(&s)?;
        // Read vision before assigning `s.model`: the agent borrow cannot overlap that write.
        let vision = {
            let agent = s.agent.as_mut().ok_or(SessionError::Busy)?;
            self.shared
                .host
                .apply_switch(agent, switch)
                .map_err(SessionError::Model)?;
            agent.supports_vision()
        };
        s.model = id.clone();
        s.vision = vision;
        s.cache.note_model_switch();
        self.shared.send(SessionEvent::ModelChanged { model: id });
        self.shared.save_locked(&mut s);
        Ok(())
    }

    fn check_idle(s: &State) -> Result<(), SessionError> {
        if s.closed {
            Err(SessionError::Closed)
        } else if s.running.is_some() || s.agent.is_none() {
            Err(SessionError::Busy)
        } else {
            Ok(())
        }
    }

    /// Cancels any run, waits for it to unwind and for pending snapshots to be written, closes the session and
    /// emits [`SessionEvent::Closed`]. Queued prompts stay in the last snapshot. Idempotent.
    pub async fn shutdown(&self) {
        let (run, task) = {
            let mut s = self.shared.lock();
            if s.closed && s.task.is_none() {
                return;
            }
            s.closed = true;
            if let Some(run) = s.running {
                let _ = self.shared.tracker.transition(run, RunState::Cancelling);
                s.cancel_requested = Some(run);
            }
            (s.running, s.task.take())
        };
        self.shared.approvals.close();
        self.shared.questions.close();
        self.shared.host.tasks().cancel_all();
        if self.shared.host.tasks().is_dirty() {
            // Task rows written since the last queued save must reach the store before it is flushed.
            let mut s = self.shared.lock();
            self.shared.save_locked(&mut s);
        }
        if let Some(run) = run {
            self.shared.cancel_run(run);
        }
        if let Some(task) = task {
            let _ = task.await;
        }
        self.flush_snapshots().await;
        self.shared.send(SessionEvent::Closed);
    }
}

impl Drop for CloseGuard {
    fn drop(&mut self) {
        let (run, was_closed) = {
            let mut s = self.shared.lock();
            let was_closed = s.closed;
            s.closed = true;
            if let Some(run) = s.running {
                let _ = self.shared.tracker.transition(run, RunState::Cancelling);
                s.cancel_requested = Some(run);
            }
            (s.running, was_closed)
        };
        self.shared.approvals.close();
        self.shared.questions.close();
        self.shared.host.tasks().cancel_all();
        if let Some(run) = run {
            self.shared.cancel_run(run);
        }
        if !was_closed {
            self.shared.send(SessionEvent::Closed);
        }
    }
}

/// Paths name the same workspace when they canonicalize to the same directory (or are equal as given when either
/// no longer exists).
/// The prompt of run `run`, the one a restored question or approval belongs to.
fn restored_prompt_text(s: &State, run: RunId) -> String {
    s.runs
        .iter()
        .find(|r| r.run == run)
        .map(|r| r.prompt.clone())
        .unwrap_or_default()
}

fn same_workspace(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
    a == b || canonical(a) == canonical(b)
}

/// Whether the desktop Resume button would offer another run for `reason`.
fn finish_can_continue(reason: &FinishReason) -> bool {
    matches!(
        reason,
        FinishReason::Interrupted
            | FinishReason::Budget(_)
            | FinishReason::Truncated
            | FinishReason::NeedsUser(_)
            | FinishReason::Error(_)
    )
}

/// Same guard as [`Agent::resume`](mc_agent::Agent::resume): an empty transcript or a trailing assistant
/// message cannot be re-issued.
fn transcript_can_resume(agent: &Agent) -> bool {
    !matches!(agent.transcript().entries().last(), None | Some(Entry::Assistant(_)))
}

/// Terminal state and failure detail for a run's finish reason.
fn terminal_state(reason: Option<&FinishReason>) -> (RunState, Option<String>) {
    match reason {
        Some(FinishReason::Done) => (RunState::Finished, None),
        Some(FinishReason::Interrupted) => (RunState::Cancelled, None),
        Some(FinishReason::Budget(kind)) => (RunState::Failed, Some(format!("budget exhausted: {}", kind.as_str()))),
        Some(FinishReason::Refused) => (RunState::Failed, Some("the model refused the request".into())),
        Some(FinishReason::Truncated) => (RunState::Failed, Some("the response hit the output limit".into())),
        Some(FinishReason::NeedsUser(why)) => (RunState::Failed, Some(format!("needs the user: {why}"))),
        Some(FinishReason::Error(why)) => (RunState::Failed, Some(why.clone())),
        None => (RunState::Failed, Some("the run ended without a summary".into())),
    }
}

/// If the run task dies without handing the agent back (a panic in a tool or provider), the session would be stuck
/// "running" forever. This guard closes it and says so.
struct RunGuard {
    shared: Arc<Shared>,
    run: RunId,
    armed: bool,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        const DETAIL: &str = "the agent task ended unexpectedly; the session was closed";
        {
            let mut s = self.shared.lock();
            s.running = None;
            s.closed = true;
            if let Some(record) = s.runs.last_mut().filter(|r| r.run == self.run) {
                record.state = RunState::Failed;
                record.detail = Some(DETAIL.into());
            }
            self.shared.tracker.finish(self.run, RunState::Failed);
            self.shared.save_locked(&mut s);
        }
        self.shared.approvals.close();
        self.shared.questions.close();
        self.shared.send(SessionEvent::Agent {
            run: self.run,
            event: AgentEvent::Error { message: DETAIL.into() },
        });
        self.shared.send(SessionEvent::Closed);
    }
}

/// Call id of a successful `edit` or `write`. The changelog already holds the new records:
/// the tool records them before it returns this result.
fn plan_notice(shared: &Shared, event: &AgentEvent) -> Option<crate::checklist::ChecklistView> {
    match event {
        AgentEvent::ToolResult {
            name, is_error: false, ..
        } if name == "plan" => shared.host.checklist().poll_notice(),
        _ => None,
    }
}

fn successful_edit_or_write(event: &AgentEvent) -> Option<String> {
    match event {
        AgentEvent::ToolResult {
            id,
            name,
            is_error: false,
            ..
        } if name == "edit" || name == "write" => Some(id.clone()),
        _ => None,
    }
}

async fn run_task(shared: Arc<Shared>, mut agent: Agent, input: RunInput, run: RunId) {
    let mut guard = RunGuard {
        shared: Arc::clone(&shared),
        run,
        armed: true,
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
    let prompt_label = input.label().to_owned();
    let agent_ref = &mut agent;
    let execute = async move {
        let _summary = match input {
            RunInput::Text(text) => agent_ref.run(text, &tx).await,
            RunInput::Blocks { blocks, .. } => agent_ref.run_blocks(blocks, &tx).await,
            RunInput::Resume => agent_ref.resume(&tx).await,
        };
        // `tx` drops here, which ends the forwarder below.
    };
    let forward = async {
        let mut finished = None;
        let mut edited = false;
        let mut resolver = PatchResolver::new(shared.host.preview_context());
        while let Some(event) = rx.recv().await {
            let resolved = resolver.observe(&event);
            if let AgentEvent::Usage { usage, .. } = &event {
                // Update before forwarding so a UI reacting to the usage event sees current ratios via `info()`.
                let now = Instant::now();
                let mut s = shared.lock();
                let ttl = shared
                    .host
                    .registry()
                    .get(&s.model)
                    .map(|spec| cache_ttl_for(&spec.provider))
                    .unwrap_or(DEFAULT_CACHE_TTL);
                s.cache.observe_request(*usage, now, ttl);
                drop(s);
            }
            if let AgentEvent::Guard { kind, .. } = &event
                && kind == "compaction"
            {
                shared.lock().cache.note_history_edited();
            }
            if matches!(event, AgentEvent::Finished(_)) {
                // Held back until the agent is stored again, so a front-end that reacts to it can prompt at once.
                finished = Some(event);
            } else {
                let changed = successful_edit_or_write(&event);
                edited |= changed.is_some();
                let plan_notice = plan_notice(&shared, &event);
                shared.send(SessionEvent::Agent { run, event });
                if let Some((call_id, resolution)) = resolved {
                    shared.send(SessionEvent::PatchResolved {
                        run,
                        call_id,
                        resolution,
                    });
                }
                if let Some(call_id) = changed {
                    shared.send(SessionEvent::ChangesUpdated {
                        run,
                        call_id,
                        changes: shared.host.uncommitted_changes(),
                    });
                }
                if let Some(view) = plan_notice {
                    shared.send(SessionEvent::ChecklistChanged {
                        revision: view.revision,
                        items: view.items,
                    });
                }
            }
        }
        (finished, edited)
    };
    let ((), (finished, edited)) = tokio::join!(execute, forward);
    let finish_reason = match &finished {
        Some(AgentEvent::Finished(summary)) => Some(summary.reason.clone()),
        _ => None,
    };
    // Goal mode: verify while the run still owns the approval registry, so the verify command can ask the user.
    let continuation = goal_after_run(
        &shared,
        run,
        finish_reason.as_ref(),
        Totals::new(agent.turns(), agent.usage(), agent.spent_usd()),
        edited,
    )
    .await;
    shared.approvals.end_run(run);
    shared.questions.end_run(run);
    let (terminal, detail) = terminal_state(finish_reason.as_ref());
    let mut s = shared.lock();
    // Under the session lock so a user edit cannot queue a note between the flush and the clear.
    agent.flush_system_notes();
    s.turns = agent.turns();
    s.usage = agent.usage();
    s.usd = agent.spent_usd();
    let committed = s.transcript.len();
    let fresh: Vec<TranscriptRecord> = agent
        .transcript()
        .records()
        .enumerate()
        .skip(committed)
        .map(|(seq, (turn, entry))| TranscriptRecord {
            seq: seq as u64,
            run,
            turn,
            entry: entry.clone(),
        })
        .collect();
    let reply_text = assistant_reply_text(&fresh);
    s.transcript.extend(fresh);
    shared.host.checklist().clear_pending_notes();
    // Only the first successful turn names the chat. Mark it done now so a queued follow-up cannot race a
    // second title generation while this one is still running in the background.
    let title_job = if !s.title_done && terminal == RunState::Finished && !s.closed {
        s.title_done = true;
        Some((prompt_label.clone(), reply_text))
    } else {
        None
    };
    s.running = None;
    s.task = None;
    if !s.closed {
        s.agent = Some(agent);
    }
    if let Some(reason) = &finish_reason {
        s.last_finish = Some(reason.clone());
    }
    if let Some(record) = s.runs.last_mut().filter(|r| r.run == run) {
        record.state = terminal;
        record.detail = detail;
        record.finish = finish_reason;
    }
    let cancelled = s.cancel_requested.take() == Some(run);
    shared.tracker.finish(run, terminal);
    guard.armed = false;
    if let Some(event) = finished {
        shared.send(SessionEvent::Agent { run, event });
    }
    if !s.queue.is_empty() && !s.closed && !s.queue_held && (cancelled || terminal != RunState::Finished) {
        s.queue_held = true;
        shared.queue_changed(&s);
    }
    let continued = continuation.is_some_and(|prompt| shared.continue_goal_locked(&mut s, prompt));
    if !continued && shared.start_next_locked(&mut s).is_none() {
        shared.save_locked(&mut s);
    }
    drop(s);

    // Titles are best-effort and detached: the run is already finished and no state lock is held here.
    if let Some((prompt, reply)) = title_job {
        let shared = Arc::clone(&shared);
        let chat_id = shared.id.clone();
        let generator = shared.title_generator.clone();
        let rt = shared.rt.clone();
        rt.spawn(async move {
            let title = match generator {
                Some(generator) => generator
                    .generate(&prompt, &reply)
                    .await
                    .unwrap_or_else(|| title_from_prompt(&prompt)),
                None => title_from_prompt(&prompt),
            };
            // Persist first, so a host that re-reads the chat list on this event sees the title. A title the
            // user set with `rename` wins: the store keeps it and the event is dropped. A failing store
            // never blocks the event; the title is best-effort and the UI still shows it.
            if let Some(store) = shared.title_store.clone() {
                let (id, text) = (chat_id.clone(), title.clone());
                let outcome = tokio::task::spawn_blocking(move || store.set_title(&id, &text)).await;
                if matches!(outcome, Ok(Ok(TitleWrite::KeptUserTitle))) {
                    return;
                }
            }
            shared.send(SessionEvent::ChatTitled { chat_id, title });
        });
    }
}

/// True once a goal step must give up: the run was cancelled, the session closed, or the goal was stopped.
fn goal_interrupted(shared: &Shared, run: RunId) -> bool {
    let s = shared.lock();
    s.closed || s.cancel_requested == Some(run) || !s.goal.as_ref().is_some_and(|g| g.is_running_run(run))
}

/// Ends the goal in `state` and tells the UI. Does nothing when the goal is no longer running `run`.
fn end_goal(shared: &Shared, run: RunId, state: GoalState) {
    let mut s = shared.lock();
    if let Some(goal) = s.goal.as_mut().filter(|g| g.is_running_run(run)) {
        goal.finish(state);
        let status = goal.status.clone();
        shared.send(SessionEvent::GoalChanged { goal: status });
    }
}

/// What the verify command did.
enum VerifyRun {
    Done {
        exit_code: i32,
        output: String,
        millis: u64,
    },
    TimedOut,
    Cancelled,
    Failed(String),
}

/// Runs `command` in the workspace on a blocking thread, polling for a stop or cancel so it can be killed.
async fn run_verify(shared: &Arc<Shared>, run: RunId, command: String, timeout: Duration) -> VerifyRun {
    let root = shared.host.root().to_path_buf();
    let watcher = Arc::clone(shared);
    let job = tokio::task::spawn_blocking(move || {
        const POLL: Duration = Duration::from_millis(40);
        let session = match mc_exec::Session::new() {
            Ok(session) => session,
            Err(error) => return VerifyRun::Failed(error.to_string()),
        };
        let started = Instant::now();
        let mut outcome = match session.start(&command, &root, false, Some(POLL), None) {
            Ok(outcome) => outcome,
            Err(error) => return VerifyRun::Failed(error.to_string()),
        };
        // Each outcome carries only the output since the last one, so collect it as it comes.
        let mut collected = String::new();
        loop {
            match outcome {
                mc_exec::Outcome::Finished {
                    exit_code,
                    duration,
                    output,
                } => {
                    collected.push_str(&output.text());
                    return VerifyRun::Done {
                        exit_code,
                        output: collected,
                        millis: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
                    };
                }
                mc_exec::Outcome::Running { job_id, output_so_far } => {
                    collected.push_str(&output_so_far.text());
                    if goal_interrupted(&watcher, run) {
                        let _ = session.kill(job_id);
                        return VerifyRun::Cancelled;
                    }
                    if started.elapsed() >= timeout {
                        let _ = session.kill(job_id);
                        return VerifyRun::TimedOut;
                    }
                    outcome = match session.wait(job_id, Some(POLL)) {
                        Ok(outcome) => outcome,
                        Err(error) => return VerifyRun::Failed(error.to_string()),
                    };
                }
            }
        }
    });
    job.await
        .unwrap_or_else(|error| VerifyRun::Failed(format!("verify task failed: {error}")))
}

fn stop_reason(closed: bool) -> GoalStopReason {
    if closed {
        GoalStopReason::Closed
    } else {
        GoalStopReason::Cancelled
    }
}

/// Goal mode, after an agent turn: check how the turn ended, get the verify command approved, run it and judge the
/// result. Returns the next iteration's prompt when the loop goes on; any other outcome has already ended the goal.
/// Always `None` for a run that is not the running goal's current iteration.
async fn goal_after_run(
    shared: &Arc<Shared>,
    run: RunId,
    reason: Option<&FinishReason>,
    totals: Totals,
    edited: bool,
) -> Option<String> {
    let (command, iteration, timeout) = {
        let mut s = shared.lock();
        let interrupted = if s.closed {
            Some(GoalStopReason::Closed)
        } else if s.cancel_requested == Some(run) {
            Some(GoalStopReason::Cancelled)
        } else {
            None
        };
        let goal = s.goal.as_mut().filter(|g| g.is_running_run(run))?;
        goal.observe(totals);
        let stop = match (interrupted, reason) {
            (Some(why), _) => Some(GoalState::Stopped { reason: why }),
            (None, Some(FinishReason::Done)) => None,
            (None, Some(FinishReason::Interrupted)) => Some(GoalState::Stopped {
                reason: GoalStopReason::Cancelled,
            }),
            (None, other) => Some(GoalState::Failed {
                reason: GoalFailure::AgentStopped(terminal_state(other).1.unwrap_or_default()),
            }),
        };
        if let Some(state) = stop {
            goal.finish(state);
            let status = goal.status.clone();
            shared.send(SessionEvent::GoalChanged { goal: status });
            return None;
        }
        (
            goal.status.verify_command.clone(),
            goal.status.iteration,
            Duration::from_millis(goal.status.limits.verify_timeout_ms),
        )
    };

    // The same approval path as the `run` tool. A cancel, stop or shutdown during the wait denies it.
    let root = shared.host.root().to_path_buf();
    let resolution = if shared.prompts {
        let ctx = mc_agent::ToolCtx::detached(format!("goal-verify-{iteration}"));
        let ask = shared.approvals.resolve(&command, &root, &ctx);
        let interrupted = async {
            while !goal_interrupted(shared, run) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::select! {
            resolution = ask => resolution,
            () = interrupted => RunResolution::Deny,
        }
    } else if shared.approvals.approve(&command, &root) {
        RunResolution::Allow {
            command: command.clone(),
            note: None,
        }
    } else {
        RunResolution::Deny
    };
    let command = match resolution {
        RunResolution::Allow { command, .. } => command,
        RunResolution::Deny => {
            let state = if goal_interrupted(shared, run) {
                GoalState::Stopped {
                    reason: stop_reason(shared.lock().closed),
                }
            } else {
                GoalState::Failed {
                    reason: GoalFailure::VerifyDenied,
                }
            };
            end_goal(shared, run, state);
            return None;
        }
    };

    let outcome = run_verify(shared, run, command, timeout).await;

    let mut s = shared.lock();
    let closed = s.closed;
    let cancelled = s.cancel_requested == Some(run);
    let goal = s.goal.as_mut().filter(|g| g.is_running_run(run))?;
    let verdict = match outcome {
        VerifyRun::Done {
            exit_code,
            output,
            millis,
        } => {
            goal.observe(totals);
            goal.judge(verify_result(exit_code, &output, millis), edited)
        }
        VerifyRun::TimedOut => {
            goal.finish(GoalState::Failed {
                reason: GoalFailure::VerifyTimeout,
            });
            Verdict::Stop
        }
        VerifyRun::Cancelled => {
            goal.finish(GoalState::Stopped {
                reason: stop_reason(closed),
            });
            Verdict::Stop
        }
        VerifyRun::Failed(why) => {
            goal.finish(if cancelled || closed {
                GoalState::Stopped {
                    reason: stop_reason(closed),
                }
            } else {
                GoalState::Failed {
                    reason: GoalFailure::VerifyLaunch(why),
                }
            });
            Verdict::Stop
        }
    };
    let status = goal.status.clone();
    shared.send(SessionEvent::GoalChanged { goal: status });
    match verdict {
        Verdict::Continue(prompt) => Some(prompt),
        Verdict::Passed | Verdict::Stop => None,
    }
}

/// Text of the assistant entries added by one run, for the title model. Bounded so a verbose first turn
/// cannot turn into a large provider request.
fn assistant_reply_text(records: &[TranscriptRecord]) -> String {
    const MAX_CHARS: usize = 1200;
    let mut out = String::new();
    for record in records {
        if let Entry::Assistant(blocks) = &record.entry {
            for block in blocks {
                if let AssistantBlock::Text(text) = block {
                    out.push_str(text);
                    out.push(' ');
                    if out.chars().count() >= MAX_CHARS {
                        return out.chars().take(MAX_CHARS).collect();
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u32, cache_read: u32) -> Usage {
        Usage {
            input,
            cache_read,
            ..Usage::default()
        }
    }

    #[test]
    fn cache_stats_handle_zero_input_and_accumulate() {
        let mut tracker = CacheTracker::default();
        let now = Instant::now();

        tracker.observe_request(Usage::default(), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.turn_hit_ratio, 0.0);
        assert_eq!(tracker.stats.session_hit_ratio, 0.0);
        assert_eq!(tracker.stats.turn_input, 0);
        assert_eq!(tracker.stats.last_miss_cause, None, "no input means no miss");

        tracker.observe_request(usage(50, 50), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.turn_hit_ratio, 0.5);
        assert_eq!(tracker.stats.session_hit_ratio, 0.5);
        assert_eq!(tracker.stats.session_input, 100);

        tracker.observe_request(usage(50, 50), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.session_input, 200);
        assert_eq!(tracker.stats.session_cache_read, 100);
        assert_eq!(tracker.stats.session_hit_ratio, 0.5);

        tracker.observe_request(usage(100, 0), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.turn_hit_ratio, 0.0);
        assert_eq!(tracker.stats.session_hit_ratio, 1.0 / 3.0);
        assert_eq!(tracker.stats.last_miss_cause, Some(CacheMissCause::Unknown));
    }

    #[test]
    fn miss_cause_after_model_switch_is_attributed_once() {
        let mut tracker = CacheTracker::default();
        let now = Instant::now();
        tracker.observe_request(usage(100, 50), now, DEFAULT_CACHE_TTL);
        tracker.note_model_switch();
        tracker.observe_request(usage(100, 0), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.last_miss_cause, Some(CacheMissCause::ModelSwitched));
        // The cause belongs to the next request only, even if that request misses again.
        tracker.observe_request(usage(100, 0), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.last_miss_cause, Some(CacheMissCause::Unknown));
        // A hit clears the reported cause.
        tracker.note_model_switch();
        tracker.observe_request(usage(100, 20), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.last_miss_cause, None);
    }

    #[test]
    fn miss_cause_after_ttl_and_unknown_within_ttl() {
        let ttl = cache_ttl_for("anthropic");
        assert!(ttl > Duration::ZERO);
        assert_eq!(cache_ttl_for("mystery-provider"), DEFAULT_CACHE_TTL);
        let start = Instant::now();

        let mut tracker = CacheTracker::default();
        tracker.observe_request(usage(100, 50), start, ttl);
        tracker.observe_request(usage(100, 0), start + ttl + Duration::from_secs(1), ttl);
        assert_eq!(tracker.stats.last_miss_cause, Some(CacheMissCause::TtlExpired));

        let mut tracker = CacheTracker::default();
        tracker.observe_request(usage(100, 50), start, ttl);
        tracker.observe_request(usage(100, 0), start + Duration::from_secs(1), ttl);
        assert_eq!(tracker.stats.last_miss_cause, Some(CacheMissCause::Unknown));
    }

    #[test]
    fn tools_changed_and_history_edited_causes_are_recorded() {
        let mut tracker = CacheTracker::default();
        let now = Instant::now();
        tracker.note_tools_changed();
        tracker.observe_request(usage(100, 0), now, DEFAULT_CACHE_TTL);
        assert_eq!(
            tracker.stats.last_miss_cause,
            Some(CacheMissCause::ToolDefinitionsChanged)
        );
        tracker.note_history_edited();
        tracker.observe_request(usage(100, 0), now, DEFAULT_CACHE_TTL);
        assert_eq!(tracker.stats.last_miss_cause, Some(CacheMissCause::HistoryEdited));
    }
}
