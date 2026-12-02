//! Tokio bridge for UI executors that are not Tokio, and a reference chat reducer.
//!
//! GPUI does not run a Tokio runtime. [`DesktopRuntime`] starts one multi-thread runtime on its own
//! thread and shuts it down on drop, bounded by [`SHUTDOWN_LIMIT`]. [`SessionHandle`] turns
//! [`Session::open_with`](crate::Session::open_with) and [`Session::resume_from_store`](crate::Session::resume_from_store)
//! into [`BridgeFuture`]s that any executor can poll (`std` wakers, GPUI `background_spawn`).
//! [`SessionEvents::poll_recv`](crate::SessionEvents::poll_recv) does not enter a Tokio context.
//!
//! [`ChatView`] plus [`apply`] is the UI-free projection a desktop maintainer can copy. It is not a widget.
//!
//! Drop sessions before the runtime. One runtime serves every chat. `CommandResult.executed` (B4) and the per-call
//! `ToolTokens` (B10) are copied onto the tool row. An `edit` preview (B11) keeps the latest [`PatchEvent`] plus
//! the section path and tag; [`SessionEvent::PatchResolved`] adds the store lookup (file, version, stale or
//! unknown, and the current text of each op's lines). [`SessionEvent::ChatTitled`] can arrive after
//! `Finished`; an empty title is ignored. [`SessionEvent::ChangesUpdated`] replaces the change list with the full
//! projection.
//! Queue rows are the full [`QueuedPrompt`], including attachment inputs. A follow-up that cannot be
//! submitted when it starts is recorded on [`ChatView::queue_rejected`].

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::Duration;

use mc_agent::{
    AgentEvent, AssistantBlock, CommandResult, CommandState, Entry, FinishReason, InjectKind, PatchEvent, TagRef,
    ToolTokens,
};
use mc_checklist::ChecklistItem;
use mc_llm::{ContentBlock, RetryNotice};
use mc_tokens::Usage;
use tokio::runtime::{Builder, Handle};

use crate::approval::{ApprovalId, ApprovalOutcome, ApprovalRequest};
use crate::patch_target::{LineTarget, PatchResolution, SectionTarget};
use crate::question::{Question, QuestionId, QuestionOutcome};
use crate::session::INTERRUPTED_BY_RESTART;
use crate::session::{Mode, RunId, Session, SessionEvent, SessionEvents, SessionOptions};
use crate::snapshot::{
    QueueId, QueuedPrompt, ResumeError, RunRecord, RunState, SessionId, SessionSnapshot, SessionSnapshotStore,
    TranscriptRecord,
};
use crate::{HostConfig, UncommittedChange};

/// How long [`DesktopRuntime`]'s drop waits for Tokio tasks before it aborts them.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(2);

/// A process-local Tokio runtime for desktop UI threads.
///
/// `start` builds it once. Further sessions share [`handle`](Self::handle). Drop signals the runtime
/// thread and joins it. Join is skipped when drop runs on that runtime, so a worker cannot deadlock
/// waiting for itself. Shutdown does not wait longer than [`SHUTDOWN_LIMIT`].
pub struct DesktopRuntime {
    handle: Handle,
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl DesktopRuntime {
    /// Starts the multi-thread runtime on a thread named `mc-runtime`.
    pub fn start() -> io::Result<Self> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let thread = thread::Builder::new().name("mc-runtime".to_owned()).spawn(move || {
            let runtime = match Builder::new_multi_thread().thread_name("mc-tokio").enable_all().build() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            };
            if ready_tx.send(Ok(runtime.handle().clone())).is_err() {
                runtime.shutdown_timeout(SHUTDOWN_LIMIT);
                return;
            }
            let _ = stop_rx.recv();
            runtime.shutdown_timeout(SHUTDOWN_LIMIT);
        })?;
        match ready_rx.recv() {
            Ok(Ok(handle)) => Ok(Self {
                handle,
                stop: Some(stop_tx),
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => match thread.join() {
                Ok(()) => Err(io::Error::other("desktop runtime exited before it started")),
                Err(payload) => std::panic::resume_unwind(payload),
            },
        }
    }

    /// Handle of the runtime started by [`start`](Self::start). Cloning it does not start another runtime.
    pub fn handle(&self) -> &Handle {
        &self.handle
    }
}

impl Drop for DesktopRuntime {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        let Some(thread) = self.thread.take() else {
            return;
        };
        let on_worker = Handle::try_current()
            .ok()
            .is_some_and(|current| current.id() == self.handle.id());
        let on_owner = thread.thread().id() == thread::current().id();
        if on_worker || on_owner {
            return;
        }
        let _ = thread.join();
    }
}

/// One-shot completion that any executor can poll. The Tokio task is spawned when the future is created.
#[must_use = "poll this future to receive the session; dropping it discards the result"]
pub struct BridgeFuture<T> {
    slot: Arc<Slot<T>>,
}

impl<T> Future for BridgeFuture<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        self.slot.poll_slot(cx)
    }
}

struct Slot<T> {
    state: Mutex<SlotState<T>>,
}

enum SlotState<T> {
    Waiting(Option<Waker>),
    Ready(T),
}

impl<T> Slot<T> {
    fn new() -> Self {
        Self {
            state: Mutex::new(SlotState::Waiting(None)),
        }
    }

    fn complete(&self, value: T) {
        let waker = {
            let mut state = lock(&self.state);
            match std::mem::replace(&mut *state, SlotState::Ready(value)) {
                SlotState::Waiting(waker) => waker,
                SlotState::Ready(_) => None,
            }
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn poll_slot(&self, cx: &mut Context<'_>) -> Poll<T> {
        let mut state = lock(&self.state);
        match std::mem::replace(&mut *state, SlotState::Waiting(None)) {
            SlotState::Ready(value) => Poll::Ready(value),
            SlotState::Waiting(_) => {
                *state = SlotState::Waiting(Some(cx.waker().clone()));
                Poll::Pending
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

fn spawn_bridge<T, F>(runtime: &DesktopRuntime, task: F) -> BridgeFuture<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let slot = Arc::new(Slot::new());
    let writer = Arc::clone(&slot);
    runtime.handle().spawn(async move {
        writer.complete(task.await);
    });
    BridgeFuture { slot }
}

/// A [`Session`] opened on a [`DesktopRuntime`], plus the event stream a non-Tokio executor polls.
pub struct SessionHandle {
    session: Session,
    events: SessionEvents,
}

impl std::fmt::Debug for SessionHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionHandle")
            .field("id", &self.session.id())
            .finish_non_exhaustive()
    }
}

impl SessionHandle {
    /// Opens a session on `runtime`. The returned future is `'static` and safe to poll off Tokio.
    ///
    /// The open task starts immediately. Poll the future to receive the handle. The runtime must
    /// stay alive until the future completes and until the session is shut down.
    /// [`HostConfig::new`](crate::HostConfig::new) leaves workspace writes on. A host built with
    /// [`HostConfig::from_settings`](crate::HostConfig::from_settings) copies the user grant, which
    /// defaults to denied.
    pub fn open(
        runtime: &DesktopRuntime,
        config: HostConfig,
        options: SessionOptions,
    ) -> BridgeFuture<Result<Self, String>> {
        let tokio = runtime.handle().clone();
        spawn_bridge(runtime, async move {
            let (session, events) = Session::open_with(config, tokio, options).await?;
            Ok(Self { session, events })
        })
    }

    /// Loads `session_id` from `store` on `runtime` and resumes it. Same polling rules as [`open`](Self::open).
    pub fn resume_from_store(
        runtime: &DesktopRuntime,
        config: HostConfig,
        store: Arc<dyn SessionSnapshotStore>,
        session_id: impl Into<String>,
    ) -> BridgeFuture<Result<Self, ResumeError>> {
        let tokio = runtime.handle().clone();
        let session_id = session_id.into();
        spawn_bridge(runtime, async move {
            let (session, events) = Session::resume_from_store(config, tokio, store, &session_id).await?;
            Ok(Self { session, events })
        })
    }

    /// Runs [`Session::shutdown`](Session::shutdown) on `runtime`.
    ///
    /// `events` still receives [`SessionEvent::Closed`]. The returned future does not require a Tokio context.
    pub fn shutdown_on(self, runtime: &DesktopRuntime) -> (BridgeFuture<()>, SessionEvents) {
        let Self { session, events } = self;
        let done = spawn_bridge(runtime, async move {
            session.shutdown().await;
        });
        (done, events)
    }

    /// Splits the handle into the cloneable [`Session`] and its single-consumer event stream, so the stream can
    /// move to an event-pump task while the session stays with the UI. [`from_parts`](Self::from_parts) reverses it.
    pub fn into_parts(self) -> (Session, SessionEvents) {
        (self.session, self.events)
    }

    /// Rejoins a [`Session`] and the [`SessionEvents`] it was opened with. The caller must pass the matching stream.
    pub fn from_parts(session: Session, events: SessionEvents) -> Self {
        Self { session, events }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn events(&mut self) -> &mut SessionEvents {
        &mut self.events
    }

    /// [`SessionEvents::poll_recv`](SessionEvents::poll_recv) for a frame or a GPUI task.
    pub fn poll_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<SessionEvent>> {
        self.events.poll_recv(cx)
    }

    pub fn try_recv(&mut self) -> Result<SessionEvent, tokio::sync::mpsc::error::TryRecvError> {
        self.events.try_recv()
    }

    pub fn drain(&mut self) -> Vec<SessionEvent> {
        self.events.drain()
    }
}

/// Where a user row came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserKind {
    /// The host called [`ChatView::push_prompt`]. The session does not echo that prompt.
    Prompt,
    /// [`AgentEvent::UserMessage`] with [`InjectKind::Steer`].
    Steer,
    /// [`AgentEvent::UserMessage`] with [`InjectKind::Queued`].
    Queued,
}

/// One line the reference view would render.
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayRow {
    User { text: String, kind: UserKind },
    Assistant { run: RunId, text: String },
    Tool(ToolRow),
    Outcome { run: RunId, reason: FinishReason },
    Notice { run: RunId, text: String },
}

/// Lifecycle of a tool row. Distinct from [`CommandState`], which is the process result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolRowState {
    Streaming,
    Running,
    Succeeded,
    Failed,
}

/// Latest streaming edit preview on a tool row (B11).
///
/// `path` and `tag` come from the newest [`PatchEvent::SectionStart`] and stay put when later events replace
/// `event`. They are the header (`[path#tag]`). `target` and `ops` are the store lookup; execution still makes the
/// final stale and unseen decisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolPreview {
    pub path: Option<String>,
    pub tag: Option<TagRef>,
    pub event: PatchEvent,
    /// Store lookup of the newest hex-tagged section, from [`SessionEvent::PatchResolved`]. `None` until it
    /// arrives and for `#NEW`, missing and placeholder tags.
    pub target: Option<SectionTarget>,
    /// Lines covered by each op of the newest section, in stream order. Cleared by a new section header.
    pub ops: Vec<LineTarget>,
}

/// A tool call keyed by the model's call id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRow {
    pub call_id: String,
    pub name: String,
    pub state: ToolRowState,
    pub arguments: String,
    pub output: String,
    pub is_error: bool,
    pub exit_code: Option<i32>,
    pub elapsed: Option<Duration>,
    pub command_state: Option<CommandState>,
    /// Command that actually ran, from `CommandResult.executed` when that field is present (B4).
    pub executed: Option<String>,
    pub truncated: bool,
    /// Token counts of the call and its result (B10); `None` until the result arrives.
    pub tokens: Option<ToolTokens>,
    /// Latest `edit` preview for this call. Boxed so [`DisplayRow`] stays small.
    /// `None` until the first [`AgentEvent::PatchPreview`].
    pub preview: Option<Box<ToolPreview>>,
}

/// An approval card keyed by [`ApprovalId`] and attached to a tool row through `call_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalPrompt {
    pub id: ApprovalId,
    pub run: RunId,
    pub call_id: String,
    pub command: String,
    pub reason: Option<String>,
    pub cwd: PathBuf,
    pub outcome: Option<ApprovalOutcome>,
}

/// A question prompt keyed by [`QuestionId`] and attached to a tool row through `call_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionPrompt {
    pub id: QuestionId,
    pub run: RunId,
    pub call_id: String,
    pub questions: Vec<Question>,
    pub outcome: Option<QuestionOutcome>,
}

/// [`SessionEvent::Resumed`] projected into the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeNotice {
    pub session_id: SessionId,
    pub last_run: RunId,
    pub turns: u32,
}

/// UI-free chat projection. Public fields are the contract a desktop view can bind to.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatView {
    pub model: String,
    pub mode: Mode,
    /// Sidebar title from [`SessionEvent::ChatTitled`].
    pub title: Option<String>,
    /// `Session::id` carried by that title event.
    pub titled_chat: Option<String>,
    /// Full uncommitted-change projection from the latest [`SessionEvent::ChangesUpdated`].
    pub changes: Vec<UncommittedChange>,
    /// Run named by that event. `Some(0)` is an undo before any prompt.
    pub changes_run: Option<RunId>,
    /// Tool call that landed or was undone.
    pub changes_call: Option<String>,
    /// Revision of [`checklist`](Self::checklist), from the latest [`SessionEvent::ChecklistChanged`].
    pub checklist_revision: u64,
    /// Full checklist for the header. Replaced, not merged, on each `ChecklistChanged`.
    pub checklist: Vec<ChecklistItem>,
    pub rows: Vec<DisplayRow>,
    /// Subagent tasks in start order, from [`SessionEvent::Task`].
    pub tasks: Vec<TaskRow>,
    /// The goal row (PLAN.md §21.6): the full status from the latest [`SessionEvent::GoalChanged`], replaced on
    /// each event. `None` until a goal starts; kept after it ends so the outcome stays visible.
    pub goal: Option<crate::GoalStatus>,
    /// Follow-ups in start order. `text` is the label; `inputs` are attachments (empty for text-only queue).
    pub queue: Vec<QueuedPrompt>,
    pub queue_held: bool,
    /// Queued prompts dropped at start because attachment validation failed, oldest first.
    pub queue_rejected: Vec<(QueueId, String)>,
    pub queue_started: Option<(QueueId, RunId)>,
    pub active_run: Option<RunId>,
    pub run_state: Option<RunState>,
    pub approvals: Vec<ApprovalPrompt>,
    /// Question prompts, keyed by [`QuestionId`]. A steer does not clear a pending question.
    pub questions: Vec<QuestionPrompt>,
    pub undelivered: Vec<String>,
    pub thinking: bool,
    /// The model request is waiting to be retried (from [`AgentEvent::Retrying`]). Cleared as soon as the
    /// request goes through (any other agent event) and when the run ends.
    pub retrying: Option<RetryNotice>,
    pub reasoning: String,
    pub last_usage: Option<Usage>,
    pub turns: u32,
    pub usd: f64,
    pub closed: bool,
    pub snapshot_error: Option<(u64, String)>,
    pub resumed: Option<ResumeNotice>,
}

/// One subagent task in the task list: the latest history row of a task plus its report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub task_id: String,
    pub title: String,
    pub role: mc_task_history::Role,
    pub phase: mc_task_history::Phase,
    pub model: Option<String>,
    pub spent_tokens: u64,
    pub reserved_tokens: u64,
    /// Why the task failed or was cancelled, when the row says so.
    pub reason: Option<String>,
    /// The final answer of a task that succeeded.
    pub report: Option<String>,
    /// The workspace and result of an `implement` task.
    pub workspace: Option<crate::tasks::TaskWorkspace>,
    /// `seq` of the latest row applied. A row with a lower or equal `seq` is a replay and is ignored.
    pub seq: u64,
    /// Rows applied to this task.
    pub records: usize,
}

impl TaskRow {
    /// The task ended: succeeded, failed, cancelled or interrupted.
    pub fn is_terminal(&self) -> bool {
        self.phase.is_terminal()
    }
}

impl ChatView {
    fn note_task(&mut self, task_id: &str, event: &crate::tasks::TaskEvent) {
        match event {
            crate::tasks::TaskEvent::Record(record) => {
                let seq = record.seq.get();
                let index = self.tasks.iter().position(|t| t.task_id == task_id);
                let row = TaskRow {
                    task_id: task_id.to_owned(),
                    title: record.title.clone(),
                    role: record.role,
                    phase: record.phase,
                    model: record.model.clone(),
                    spent_tokens: record.budget.spent_tokens,
                    reserved_tokens: record.budget.reserved_tokens,
                    reason: record.reason.clone(),
                    report: index.and_then(|i| self.tasks[i].report.clone()),
                    workspace: index.and_then(|i| self.tasks[i].workspace.clone()),
                    seq,
                    records: 1,
                };
                match index {
                    Some(i) if self.tasks[i].seq >= seq => {}
                    Some(i) => {
                        let records = self.tasks[i].records + 1;
                        self.tasks[i] = TaskRow { records, ..row };
                    }
                    None => self.tasks.push(row),
                }
            }
            crate::tasks::TaskEvent::Report { text } => {
                if let Some(task) = self.tasks.iter_mut().find(|t| t.task_id == task_id) {
                    task.report = Some(text.clone());
                }
            }
            crate::tasks::TaskEvent::Workspace(workspace) => {
                if let Some(task) = self.tasks.iter_mut().find(|t| t.task_id == task_id) {
                    task.workspace = Some((**workspace).clone());
                }
            }
        }
    }

    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            mode: Mode::Build,
            title: None,
            titled_chat: None,
            changes: Vec::new(),
            changes_run: None,
            changes_call: None,
            checklist_revision: 0,
            checklist: Vec::new(),
            rows: Vec::new(),
            tasks: Vec::new(),
            goal: None,
            queue: Vec::new(),
            queue_held: false,
            queue_rejected: Vec::new(),
            queue_started: None,
            active_run: None,
            run_state: None,
            approvals: Vec::new(),
            questions: Vec::new(),
            undelivered: Vec::new(),
            thinking: false,
            retrying: None,
            reasoning: String::new(),
            last_usage: None,
            turns: 0,
            usd: 0.0,
            closed: false,
            snapshot_error: None,
            resumed: None,
        }
    }

    /// Records the prompt the host just passed to [`Session::prompt`](Session::prompt).
    /// Empty text is ignored.
    pub fn push_prompt(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        self.rows.push(DisplayRow::User {
            text,
            kind: UserKind::Prompt,
        });
    }

    /// Applies `SessionEvent::ChatTitled` (B8): `chat_id` equals [`Session::id`](Session::id).
    /// An empty title leaves the view unchanged.
    pub fn note_title(&mut self, chat_id: impl Into<String>, title: impl Into<String>) {
        let title = title.into();
        if title.is_empty() {
            return;
        }
        self.titled_chat = Some(chat_id.into());
        self.title = Some(title);
    }

    pub fn tool(&self, call_id: &str) -> Option<&ToolRow> {
        self.rows.iter().rev().find_map(|row| match row {
            DisplayRow::Tool(tool) if tool.call_id == call_id => Some(tool),
            _ => None,
        })
    }

    pub fn approval(&self, id: ApprovalId) -> Option<&ApprovalPrompt> {
        self.approvals.iter().find(|prompt| prompt.id == id)
    }

    pub fn approvals_for_call<'a>(&'a self, call_id: &'a str) -> impl Iterator<Item = &'a ApprovalPrompt> + 'a {
        self.approvals.iter().filter(move |prompt| prompt.call_id == call_id)
    }

    pub fn question(&self, id: QuestionId) -> Option<&QuestionPrompt> {
        self.questions.iter().find(|prompt| prompt.id == id)
    }

    pub fn questions_for_call<'a>(&'a self, call_id: &'a str) -> impl Iterator<Item = &'a QuestionPrompt> + 'a {
        self.questions.iter().filter(move |prompt| prompt.call_id == call_id)
    }
}

impl ChatView {
    /// Builds the view of a stored chat from its snapshot, without resuming it (for the sidebar's "open chat").
    ///
    /// Rows come from [`from_records`](Self::from_records). The model, mode, turn and cost totals, queue and
    /// checklist come from the snapshot. A trailing run that never reached a terminal state (the process stopped
    /// mid-run) shows as [`RunState::Failed`] with an [`INTERRUPTED_BY_RESTART`] notice, as resume would record it.
    /// Nothing is live: no approvals, questions or active run, and `title` is `None` (the chat store keeps it).
    pub fn from_snapshot(snapshot: &SessionSnapshot) -> Self {
        let mut view = Self::from_records(snapshot.model.clone(), &snapshot.runs, &snapshot.transcript);
        view.mode = snapshot.mode;
        view.turns = snapshot.turns;
        view.usd = snapshot.usd;
        view.queue = snapshot.queue.clone();
        view.queue_held = snapshot.queue_held;
        view.goal = snapshot.goal.clone().map(|mut goal| {
            // A stored running goal is not live; the session resumes it stopped.
            if goal.state.is_running() {
                goal.state = crate::GoalState::Stopped {
                    reason: crate::GoalStopReason::Restart,
                };
            }
            goal
        });
        view.checklist_revision = snapshot.checklist.revision;
        view.checklist = snapshot
            .checklist
            .items
            .iter()
            .filter_map(|item| crate::checklist::item_from_snap(item).ok())
            .collect();
        view.tasks = snapshot
            .tasks
            .iter()
            .filter_map(crate::tasks::TaskSnapshot::latest_row)
            .collect();
        view
    }

    /// Rebuilds display rows from stored runs and transcript records.
    ///
    /// Matches the live reduction on user, assistant and tool rows: the first user entry of a run is a
    /// [`UserKind::Prompt`] and later ones are [`UserKind::Steer`] (a stored queued prompt starts its own run, so
    /// `Queued` is not recoverable). Tool rows carry the call's arguments as compact JSON, the result text and
    /// whether it was an error. Fields only seen live (elapsed time, exit code, tokens, edit previews) stay empty.
    /// A finished run adds its [`DisplayRow::Outcome`]; a failed run's detail becomes a [`DisplayRow::Notice`].
    pub fn from_records(model: impl Into<String>, runs: &[RunRecord], records: &[TranscriptRecord]) -> Self {
        let mut view = Self::new(model);
        let mut next = 0;
        let mut seen_user: Option<RunId> = None;
        for run in runs {
            while next < records.len() && records[next].run <= run.run {
                push_record(&mut view, &records[next], &mut seen_user);
                next += 1;
            }
            let state = if run.state.is_terminal() {
                run.state
            } else {
                RunState::Failed
            };
            if !run.state.is_terminal() {
                view.rows.push(DisplayRow::Notice {
                    run: run.run,
                    text: INTERRUPTED_BY_RESTART.to_owned(),
                });
            } else if let Some(detail) = run.detail.as_ref().filter(|_| state == RunState::Failed) {
                view.rows.push(DisplayRow::Notice {
                    run: run.run,
                    text: detail.clone(),
                });
            }
            if let Some(reason) = &run.finish {
                view.rows.push(DisplayRow::Outcome {
                    run: run.run,
                    reason: reason.clone(),
                });
            }
            view.run_state = Some(state);
        }
        for record in &records[next..] {
            push_record(&mut view, record, &mut seen_user);
        }
        view
    }
}

fn push_record(view: &mut ChatView, record: &TranscriptRecord, seen_user: &mut Option<RunId>) {
    let run = record.run;
    match &record.entry {
        Entry::User(text) => push_stored_user(view, run, text.clone(), seen_user),
        Entry::UserBlocks(blocks) => {
            let text: Vec<&str> = blocks
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            push_stored_user(
                view,
                run,
                text.join(
                    "
",
                ),
                seen_user,
            );
        }
        Entry::Assistant(blocks) => {
            let mut open = false;
            for block in blocks {
                match block {
                    AssistantBlock::Text(text) => {
                        if open && let Some(DisplayRow::Assistant { text: buffer, .. }) = view.rows.last_mut() {
                            buffer.push_str(text);
                        } else {
                            view.rows.push(DisplayRow::Assistant {
                                run,
                                text: text.clone(),
                            });
                        }
                        open = true;
                    }
                    AssistantBlock::Call(call) => {
                        open = false;
                        let index = ensure_tool(view, &call.id, &call.name);
                        if let DisplayRow::Tool(tool) = &mut view.rows[index] {
                            tool.arguments = call.args.to_string();
                            tool.state = ToolRowState::Running;
                        }
                    }
                    AssistantBlock::Thinking(_) => {}
                }
            }
        }
        Entry::ToolResults { results, notes } => {
            for result in results {
                let index = ensure_tool(view, &result.id, "");
                if let DisplayRow::Tool(tool) = &mut view.rows[index] {
                    tool.output.clone_from(&result.text);
                    finish_tool(tool, result.is_error, None);
                }
            }
            for note in notes {
                view.rows.push(DisplayRow::Notice {
                    run,
                    text: note.clone(),
                });
            }
        }
        Entry::System(text) => view.rows.push(DisplayRow::Notice {
            run,
            text: text.clone(),
        }),
        Entry::Compaction(c) => view.rows.push(DisplayRow::Notice {
            run,
            text: format!("[compaction {}..{}] {}", c.from, c.to, c.summary),
        }),
    }
}

fn push_stored_user(view: &mut ChatView, run: RunId, text: String, seen_user: &mut Option<RunId>) {
    let kind = if *seen_user == Some(run) {
        UserKind::Steer
    } else {
        UserKind::Prompt
    };
    *seen_user = Some(run);
    view.rows.push(DisplayRow::User { text, kind });
}

/// Folds `event` into `view`. Unknown future variants should gain an arm here rather than a wildcard.
pub fn apply(view: &mut ChatView, event: &SessionEvent) {
    match event {
        SessionEvent::RunStarted { run } => view.active_run = Some(*run),
        SessionEvent::RunState { run, state } => {
            view.run_state = Some(*state);
            if state.is_terminal() {
                view.active_run = None;
                view.thinking = false;
                view.retrying = None;
            } else {
                view.active_run = Some(*run);
            }
        }
        SessionEvent::Agent { run, event } => apply_agent(view, *run, event),
        SessionEvent::ApprovalRequested(request) => upsert_approval(view, request),
        SessionEvent::ApprovalResolved { run, id, outcome } => resolve_approval(view, *run, *id, *outcome),
        SessionEvent::QuestionAsked {
            run,
            id,
            call_id,
            questions,
        } => upsert_question(view, *run, *id, call_id, questions),
        SessionEvent::QuestionResolved { run, id, outcome } => resolve_question(view, *run, *id, *outcome),
        SessionEvent::QueueChanged { items, held } => {
            view.queue = items.clone();
            view.queue_held = *held;
        }
        SessionEvent::QueuedPromptStarted { id, run } => view.queue_started = Some((*id, *run)),
        SessionEvent::QueueRejected { id, message } => view.queue_rejected.push((*id, message.clone())),
        SessionEvent::SteerUndelivered { text, .. } => {
            if !text.is_empty() {
                view.undelivered.push(text.clone());
            }
        }
        SessionEvent::Resumed {
            session_id,
            last_run,
            turns,
        } => {
            view.resumed = Some(ResumeNotice {
                session_id: session_id.clone(),
                last_run: *last_run,
                turns: *turns,
            });
            view.turns = *turns;
        }
        SessionEvent::SnapshotFailed { revision, message } => {
            view.snapshot_error = Some((*revision, message.clone()));
        }
        SessionEvent::ModeChanged(mode) => view.mode = *mode,
        SessionEvent::ModelChanged { model } => view.model = model.clone(),
        SessionEvent::ChatTitled { chat_id, title } => view.note_title(chat_id, title),
        SessionEvent::ChangesUpdated { run, call_id, changes } => {
            view.changes_run = Some(*run);
            view.changes_call = Some(call_id.clone());
            view.changes.clone_from(changes);
        }
        SessionEvent::ChecklistChanged { revision, items } => {
            view.checklist_revision = *revision;
            view.checklist.clone_from(items);
        }
        SessionEvent::Task { task_id, event } => view.note_task(task_id, event),
        SessionEvent::GoalChanged { goal } => view.goal = Some(goal.clone()),
        SessionEvent::PatchResolved {
            call_id, resolution, ..
        } => note_resolution(view, call_id, resolution),
        SessionEvent::Closed => {
            view.closed = true;
            view.active_run = None;
            view.thinking = false;
            view.retrying = None;
        }
    }
}

/// [`apply`] over a slice, in order.
pub fn apply_all(view: &mut ChatView, events: &[SessionEvent]) {
    for event in events {
        apply(view, event);
    }
}

fn apply_agent(view: &mut ChatView, run: RunId, event: &AgentEvent) {
    if !matches!(event, AgentEvent::Retrying { .. }) {
        view.retrying = None;
    }
    match event {
        AgentEvent::Retrying {
            attempt,
            max_retries,
            delay_ms,
            reason,
        } => {
            view.retrying = Some(RetryNotice {
                attempt: *attempt,
                max_retries: *max_retries,
                delay_ms: *delay_ms,
                reason: reason.clone(),
            })
        }
        AgentEvent::TextDelta(text) => {
            view.thinking = false;
            push_assistant(view, run, text);
        }
        AgentEvent::Thinking => view.thinking = true,
        AgentEvent::ReasoningSummaryDelta(text) => view.reasoning.push_str(text),
        AgentEvent::ToolStarted { id, name } => {
            let _ = ensure_tool(view, id, name);
        }
        AgentEvent::ToolArgsDelta { id, delta } => {
            let index = ensure_tool(view, id, "");
            if let DisplayRow::Tool(tool) = &mut view.rows[index] {
                tool.arguments.push_str(delta);
            }
        }
        AgentEvent::PatchPreview { id, event } => {
            let index = ensure_tool(view, id, "");
            if let DisplayRow::Tool(tool) = &mut view.rows[index] {
                note_preview(tool, event);
            }
        }
        AgentEvent::ToolRunning { id, name } => {
            let index = ensure_tool(view, id, name);
            if let DisplayRow::Tool(tool) = &mut view.rows[index]
                && !matches!(tool.state, ToolRowState::Succeeded | ToolRowState::Failed)
            {
                tool.state = ToolRowState::Running;
            }
        }
        AgentEvent::ToolProgress { id, text } => {
            let index = ensure_tool(view, id, "");
            if let DisplayRow::Tool(tool) = &mut view.rows[index] {
                if !tool.output.is_empty() && !text.is_empty() {
                    tool.output.push('\n');
                }
                tool.output.push_str(text);
            }
        }
        AgentEvent::ToolResult {
            id,
            name,
            text,
            is_error,
            command,
            tokens,
            ..
        } => {
            let index = ensure_tool(view, id, name);
            if let DisplayRow::Tool(tool) = &mut view.rows[index] {
                tool.output = text.clone();
                tool.tokens = *tokens;
                finish_tool(tool, *is_error, command.as_ref());
            }
        }
        AgentEvent::Usage { usage, .. } => view.last_usage = Some(*usage),
        AgentEvent::TurnDone { .. } => {}
        AgentEvent::UserMessage { text, kind } => {
            let kind = match kind {
                InjectKind::Steer => UserKind::Steer,
                InjectKind::Queued => UserKind::Queued,
            };
            view.rows.push(DisplayRow::User {
                text: text.clone(),
                kind,
            });
        }
        AgentEvent::Guard { kind, detail } => {
            view.rows.push(DisplayRow::Notice {
                run,
                text: format!("guard {kind}: {detail}"),
            });
        }
        AgentEvent::BudgetWarning { kind, used, limit } => {
            view.rows.push(DisplayRow::Notice {
                run,
                text: format!("budget {}: {used}/{limit}", kind.as_str()),
            });
        }
        AgentEvent::Error { message } => {
            view.rows.push(DisplayRow::Notice {
                run,
                text: message.clone(),
            });
        }
        AgentEvent::Finished(summary) => {
            view.rows.push(DisplayRow::Outcome {
                run,
                reason: summary.reason.clone(),
            });
            view.turns = summary.turns;
            view.last_usage = Some(summary.usage);
            view.usd = summary.usd;
            view.active_run = None;
            view.thinking = false;
        }
    }
}

fn push_assistant(view: &mut ChatView, run: RunId, text: &str) {
    // A tool row between deltas starts a new bubble. Outcome and notice rows do not.
    if let Some(index) = view
        .rows
        .iter()
        .rposition(|row| matches!(row, DisplayRow::Assistant { run: open, .. } if *open == run))
        && !view.rows[index + 1..]
            .iter()
            .any(|row| matches!(row, DisplayRow::Tool(_)))
        && let DisplayRow::Assistant { text: buffer, .. } = &mut view.rows[index]
    {
        buffer.push_str(text);
        return;
    }
    view.rows.push(DisplayRow::Assistant {
        run,
        text: text.to_owned(),
    });
}

fn ensure_tool(view: &mut ChatView, id: &str, name: &str) -> usize {
    if let Some(index) = view
        .rows
        .iter()
        .rposition(|row| matches!(row, DisplayRow::Tool(tool) if tool.call_id == id))
    {
        if let DisplayRow::Tool(tool) = &mut view.rows[index]
            && !name.is_empty()
        {
            tool.name = name.to_owned();
        }
        return index;
    }
    view.rows.push(DisplayRow::Tool(ToolRow {
        call_id: id.to_owned(),
        name: name.to_owned(),
        state: ToolRowState::Streaming,
        arguments: String::new(),
        output: String::new(),
        is_error: false,
        exit_code: None,
        elapsed: None,
        command_state: None,
        executed: None,
        truncated: false,
        tokens: None,
        preview: None,
    }));
    view.rows.len() - 1
}

fn note_preview(tool: &mut ToolRow, event: &PatchEvent) {
    let section = match event {
        PatchEvent::SectionStart { path, tag, .. } => Some((path.clone(), tag.clone())),
        _ => None,
    };
    match tool.preview.as_mut() {
        Some(preview) => {
            if let Some((path, tag)) = section {
                preview.path = Some(path);
                preview.tag = Some(tag);
                preview.target = None;
                preview.ops.clear();
            }
            preview.event = event.clone();
        }
        None => {
            let (path, tag) = match section {
                Some((path, tag)) => (Some(path), Some(tag)),
                None => (None, None),
            };
            tool.preview = Some(Box::new(ToolPreview {
                path,
                tag,
                event: event.clone(),
                target: None,
                ops: Vec::new(),
            }));
        }
    }
}

fn note_resolution(view: &mut ChatView, call_id: &str, resolution: &PatchResolution) {
    let index = ensure_tool(view, call_id, "");
    let DisplayRow::Tool(tool) = &mut view.rows[index] else {
        return;
    };
    let Some(preview) = tool.preview.as_mut() else {
        return;
    };
    // A resolution for a header the row has already moved past would pair lines with the wrong file.
    if preview.path.as_deref() != Some(resolution.target.path.as_str()) {
        return;
    }
    match &resolution.lines {
        None => {
            preview.target = Some(resolution.target.clone());
            preview.ops.clear();
        }
        Some(lines) => {
            preview.target = Some(resolution.target.clone());
            preview.ops.push(lines.clone());
        }
    }
}

fn finish_tool(tool: &mut ToolRow, is_error: bool, command: Option<&CommandResult>) {
    tool.is_error = is_error;
    let Some(command) = command else {
        tool.state = if is_error {
            ToolRowState::Failed
        } else {
            ToolRowState::Succeeded
        };
        return;
    };
    tool.exit_code = command.exit_code;
    tool.elapsed = Some(command.duration);
    tool.command_state = Some(command.state);
    tool.truncated = command.truncated;
    tool.executed = command.executed.clone();
    tool.state = match command.state {
        CommandState::Running => ToolRowState::Running,
        CommandState::Exited if command.exit_code == Some(0) && !is_error => ToolRowState::Succeeded,
        _ => ToolRowState::Failed,
    };
}

fn upsert_approval(view: &mut ChatView, request: &ApprovalRequest) {
    let prompt = ApprovalPrompt {
        id: request.id,
        run: request.run,
        call_id: request.call_id.clone(),
        command: request.command.clone(),
        reason: request.reason.clone(),
        cwd: request.cwd.clone(),
        outcome: None,
    };
    if let Some(existing) = view.approvals.iter_mut().find(|item| item.id == request.id) {
        let outcome = existing.outcome;
        *existing = prompt;
        existing.outcome = outcome;
        return;
    }
    view.approvals.push(prompt);
}

fn upsert_question(view: &mut ChatView, run: RunId, id: QuestionId, call_id: &str, questions: &[Question]) {
    let prompt = QuestionPrompt {
        id,
        run,
        call_id: call_id.to_owned(),
        questions: questions.to_vec(),
        outcome: None,
    };
    if let Some(existing) = view.questions.iter_mut().find(|item| item.id == id) {
        let outcome = existing.outcome;
        *existing = prompt;
        existing.outcome = outcome;
        return;
    }
    view.questions.push(prompt);
}

fn resolve_question(view: &mut ChatView, run: RunId, id: QuestionId, outcome: QuestionOutcome) {
    if let Some(prompt) = view.questions.iter_mut().find(|item| item.id == id) {
        prompt.outcome = Some(outcome);
        return;
    }
    view.questions.push(QuestionPrompt {
        id,
        run,
        call_id: String::new(),
        questions: Vec::new(),
        outcome: Some(outcome),
    });
}

fn resolve_approval(view: &mut ChatView, run: RunId, id: ApprovalId, outcome: ApprovalOutcome) {
    if let Some(prompt) = view.approvals.iter_mut().find(|item| item.id == id) {
        prompt.outcome = Some(outcome);
        return;
    }
    view.approvals.push(ApprovalPrompt {
        id,
        run,
        call_id: String::new(),
        command: String::new(),
        reason: None,
        cwd: PathBuf::new(),
        outcome: Some(outcome),
    });
}
