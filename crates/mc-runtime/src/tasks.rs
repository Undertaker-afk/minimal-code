//! Subagent tasks for a session (PLAN.md §21.3, §7.8).
//!
//! A [`TaskBoard`] runs child agents through the standard `mc-agent` loop and records every phase change
//! and usage sample as an `mc-task-history` row. Each row is also published as
//! [`SessionEvent::Task`](crate::SessionEvent::Task), so a front-end follows the same stream it replays
//! from [`TaskBoard::history`]. Each task is registered with an `mc-task-mailbox` broker, which fixes its
//! identity and the per-session task cap; the broker revokes the task when it ends.
//!
//! Roles: `explore` and `review` are read-only (plan-mode tools, no `run`, `ask` or `task`, a private checklist).
//! `implement` works in its own workspace (a detached git worktree of the session root at `HEAD`, or a scratch copy
//! when the root is not a git repository) with write access confined to it and no shell. Its result is never merged
//! on its own: [`TaskBoard::apply`] (through [`Session::apply_task`](crate::Session::apply_task)) brings the net
//! changes into the parent workspace and the session change log, so `undo_call` can take them back, and
//! [`TaskBoard::discard`] removes the workspace. A workspace whose result is not applied yet is kept at shutdown.
//!
//! [`TaskBoard::steer`] delivers a message to a running task through its `mc-task-mailbox` inbox; the child sees it
//! at its next turn boundary, the way a session steer reaches the agent. Task history is exported with
//! [`TaskBoard::to_snapshot`] and restored by [`TaskBoard::install`]: a task that was running comes back `failed`
//! with an interrupted reason, finished tasks keep their rows, report and workspace result.

use std::{
    collections::HashMap,
    fmt, fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use mc_agent::{AgentEvent, FinishReason, Tool, ToolCtx, ToolResult};
use mc_changes::{CaptureRequest, ChangeKind, ChangeLog, FileSnapshot, UncommittedChange, capture};
use mc_task_history::{
    AttemptId, Budget, Checks, Draft, EventKey, HistoryRecord, HistoryStore, MemoryHistory, Order, Phase, Query,
    RecordKind, Role, Sandbox, SessionId as HistorySession, TaskId, TaskQuery,
};
use mc_task_mailbox::{
    Broker, ClientKey, Config as BrokerConfig, DeliveryBody, MessageId, ReplyKind, ReplyPayload, RequestPayload,
    SendRequest, SessionId as MailboxSession, TaskHandle, TaskId as MailboxTask,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
};

use crate::{
    change_record::ChangeRecord,
    host::{AgentHost, ChildSpec},
    session::SessionEvent,
    worktree::{self, Checkout},
};

pub use crate::worktree::WorkspaceKind;

/// Longest brief accepted, in characters.
pub const MAX_BRIEF_CHARS: usize = 8_000;
/// Longest report kept per task, in characters.
pub const MAX_REPORT_CHARS: usize = 4_000;
/// Rows returned by one [`TaskBoard::history`] call.
const HISTORY_PAGE: u32 = 100;
const TITLE_CHARS: usize = 60;
const CANCEL_RETRY: Duration = Duration::from_millis(10);
/// How often a running child looks at its mailbox.
const MAILBOX_POLL: Duration = Duration::from_millis(15);
/// Longest steer message, in characters (the mailbox caps a body at 4096 bytes).
pub const MAX_STEER_CHARS: usize = 1_000;
/// The mailbox id of the parent session.
const PARENT_ID: &str = "parent";
/// Call id of the changes a task contributed to the parent workspace: `apply-task-N`.
const APPLY_PREFIX: &str = "apply-";
const INTERRUPTED_REASON: &str = "interrupted: the session closed before the task finished";

/// Session limits for subagents. The defaults follow PLAN.md §21.3.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskLimits {
    /// Tasks that may run at once. A start beyond this is refused, not queued.
    pub max_concurrent: usize,
    /// Tokens reserved per task (input + cache writes + output + reasoning). A task that spends them all
    /// is stopped and ends `failed`.
    pub reserved_tokens: u64,
}

impl Default for TaskLimits {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            reserved_tokens: 200_000,
        }
    }
}

/// What to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskStart {
    /// The task's fresh-context prompt.
    pub brief: String,
    pub role: Role,
    /// Row title; the first line of the brief when `None`.
    pub title: Option<String>,
}

impl TaskStart {
    pub fn new(role: Role, brief: impl Into<String>) -> Self {
        Self {
            brief: brief.into(),
            role,
            title: None,
        }
    }
}

/// One live task fact, carried by [`SessionEvent::Task`](crate::SessionEvent::Task).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskEvent {
    /// A history row was appended: a phase change, a usage sample or an annotation. The latest row of a task
    /// is its state.
    Record(Box<HistoryRecord>),
    /// The task's final answer, sent once, before the terminal [`Record`](Self::Record) of a task that ran.
    Report { text: String },
    /// The workspace of an `implement` task changed: created, finished with a result, applied or discarded.
    Workspace(Box<TaskWorkspace>),
}

/// Whether an `implement` task's workspace result has reached the parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceState {
    /// The task is still working in it.
    Active,
    /// The task ended with changes that are not applied yet. The workspace is kept (also at shutdown) until
    /// [`TaskBoard::apply`] or [`TaskBoard::discard`].
    Pending,
    /// The task ended without changes; the workspace was removed.
    Clean,
    /// The changes were applied to the parent workspace.
    Applied,
    /// The workspace was discarded and its changes dropped.
    Discarded,
}

/// One file of an `implement` task's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskFile {
    /// Workspace-relative `/` path.
    pub path: String,
    /// `added`, `modified` or `deleted`.
    pub status: &'static str,
    pub added_lines: usize,
    pub removed_lines: usize,
}

/// The workspace and result of an `implement` task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskWorkspace {
    /// The checkout the child worked in.
    pub path: PathBuf,
    pub kind: WorkspaceKind,
    /// The branch the session root was on when the workspace was made. The workspace itself is a detached
    /// checkout of `base_commit`; it has no branch of its own. `None` for a scratch copy or a detached `HEAD`.
    pub branch: Option<String>,
    pub base_commit: Option<String>,
    pub state: WorkspaceState,
    /// Net file changes. Empty while the task runs.
    pub files: Vec<TaskFile>,
    /// `N files changed, +A -R` followed by one line per file. Empty while the task runs.
    pub diff_summary: String,
}

/// The latest state of one task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSummary {
    pub task_id: String,
    /// The latest history row.
    pub latest: HistoryRecord,
    /// The final answer, once the task ended with one.
    pub report: Option<String>,
    /// The workspace of an `implement` task.
    pub workspace: Option<TaskWorkspace>,
}

/// Why a task call was refused. A refused call changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskError {
    /// The board is not attached to a live session (headless host, or the session closed).
    Unavailable,
    EmptyBrief,
    BriefTooLong {
        max: usize,
    },
    /// The role cannot run in this session.
    RoleUnavailable(Role),
    /// `implement` needs file writes, which this host does not allow.
    WriteDenied,
    /// `max` tasks already run.
    TooManyRunning {
        max: usize,
    },
    /// No task has this id in this session.
    UnknownTask(String),
    /// The child could not be built (provider, credentials, ...).
    Model(String),
    /// The history store or mailbox refused a row.
    Storage(String),
    /// The task is still running; apply and discard wait until it ends.
    StillRunning(String),
    /// The task has ended; there is nobody to steer.
    NotRunning(String),
    /// The call needs an `implement` task.
    NotImplement(String),
    /// Only a task that succeeded can be applied; a failed or cancelled one can only be discarded.
    NotSucceeded(String),
    /// The task changed nothing, so there is nothing to apply.
    NothingToApply(String),
    /// The task's changes are already in the parent workspace.
    AlreadyApplied(String),
    /// The task's workspace was discarded.
    AlreadyDiscarded(String),
    /// The parent files changed since the task started; nothing was written. Each path is workspace-relative.
    Conflict {
        paths: Vec<String>,
    },
    /// A prompt is in flight; applying waits until it finishes, like undo.
    RunInFlight,
    /// The steer text is empty.
    EmptySteer,
    SteerTooLong {
        max: usize,
    },
    /// The task's workspace could not be made, written or removed.
    Worktree(String),
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("subagents are not available in this session"),
            Self::EmptyBrief => f.write_str("the task brief is empty"),
            Self::BriefTooLong { max } => write!(f, "the task brief is longer than {max} characters"),
            Self::RoleUnavailable(role) => write!(f, "role `{role}` is not available"),
            Self::WriteDenied => f.write_str("implement tasks need file writes, which are not allowed here"),
            Self::StillRunning(id) => write!(f, "task `{id}` is still running"),
            Self::NotRunning(id) => write!(f, "task `{id}` has ended"),
            Self::NotImplement(id) => write!(f, "task `{id}` is not an implement task"),
            Self::NotSucceeded(id) => write!(f, "task `{id}` did not succeed; only discard applies"),
            Self::NothingToApply(id) => write!(f, "task `{id}` changed nothing"),
            Self::AlreadyApplied(id) => write!(f, "task `{id}` is already applied"),
            Self::AlreadyDiscarded(id) => write!(f, "task `{id}` was discarded"),
            Self::Conflict { paths } => write!(f, "the workspace changed since the task started: {}", paths.join(", ")),
            Self::RunInFlight => f.write_str("a prompt is in flight; apply waits until it finishes"),
            Self::EmptySteer => f.write_str("the steer message is empty"),
            Self::SteerTooLong { max } => write!(f, "the steer message is longer than {max} characters"),
            Self::Worktree(message) => f.write_str(message),
            Self::TooManyRunning { max } => write!(f, "{max} tasks are already running"),
            Self::UnknownTask(id) => write!(f, "no task `{id}`"),
            Self::Model(message) | Self::Storage(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for TaskError {}

struct Bound {
    session: HistorySession,
    events: mpsc::UnboundedSender<SessionEvent>,
    host: Weak<AgentHost>,
    rt: Handle,
}

struct TaskMeta {
    id: TaskId,
    role: Role,
    title: String,
    model: String,
    provider: String,
    attempt: AttemptId,
    phase: Phase,
    budget: Budget,
    report: Option<String>,
    cancel: watch::Sender<bool>,
    done: watch::Sender<bool>,
    /// The child's mailbox capability; `None` for a restored task.
    mailbox: Option<TaskHandle>,
    ws: Option<WsMeta>,
}

/// The private side of a [`TaskWorkspace`].
struct WsMeta {
    checkout: Checkout,
    state: WorkspaceState,
    /// What the child's edits recorded; the net changes are computed from it when the task ends.
    log: Arc<Mutex<ChangeLog>>,
    /// Net changes against the base, ready to apply.
    net: Vec<UncommittedChange>,
}

impl TaskMeta {
    fn workspace_view(&self) -> Option<TaskWorkspace> {
        let ws = self.ws.as_ref()?;
        let files: Vec<TaskFile> = ws.net.iter().map(file_of).collect();
        let diff_summary = if matches!(ws.state, WorkspaceState::Active) {
            String::new()
        } else {
            summarize(&files)
        };
        Some(TaskWorkspace {
            path: ws.checkout.root.clone(),
            kind: ws.checkout.kind,
            branch: ws.checkout.branch.clone(),
            base_commit: ws.checkout.base_commit.clone(),
            state: ws.state,
            files,
            diff_summary,
        })
    }
}

struct Inner {
    history: Box<dyn HistoryStore + Send>,
    tasks: HashMap<String, TaskMeta>,
    order: Vec<String>,
}

/// Runs and records a session's subagents. Created by [`AgentHost`]; a session attaches it.
pub struct TaskBoard {
    limits: TaskLimits,
    bound: OnceLock<Bound>,
    broker: Mutex<Option<Broker>>,
    inner: Mutex<Inner>,
    next_task: AtomicU64,
    next_key: AtomicU64,
    next_steer: AtomicU64,
    /// The parent's mailbox handle, the sender of steers.
    parent: Mutex<Option<TaskHandle>>,
    /// Set at session shutdown: finishing tasks drop their workspace unless it holds an unapplied result.
    closing: AtomicBool,
    /// Task state changed since the last [`to_snapshot`](TaskBoard::to_snapshot).
    dirty: AtomicBool,
    on_change: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Restored tasks, applied when the board is bound.
    restore: Mutex<Vec<TaskSnapshot>>,
}

impl TaskBoard {
    pub(crate) fn new(limits: TaskLimits) -> Self {
        Self {
            limits,
            bound: OnceLock::new(),
            broker: Mutex::new(None),
            inner: Mutex::new(Inner {
                history: Box::new(MemoryHistory::new()),
                tasks: HashMap::new(),
                order: Vec::new(),
            }),
            next_task: AtomicU64::new(0),
            next_key: AtomicU64::new(0),
            next_steer: AtomicU64::new(0),
            parent: Mutex::new(None),
            closing: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            on_change: OnceLock::new(),
            restore: Mutex::new(Vec::new()),
        }
    }

    /// Attaches the board to its session. Later calls are ignored.
    pub(crate) fn bind(
        &self,
        session_id: &str,
        events: mpsc::UnboundedSender<SessionEvent>,
        host: &Arc<AgentHost>,
        rt: Handle,
    ) {
        let Ok(session) = HistorySession::new(sanitize_id(session_id)) else {
            return;
        };
        let Ok(mailbox_session) = MailboxSession::new(sanitize_id(session_id)) else {
            return;
        };
        let bound = Bound {
            session,
            events,
            host: Arc::downgrade(host),
            rt,
        };
        if self.bound.set(bound).is_ok() {
            let broker = Broker::new(mailbox_session, BrokerConfig::default());
            if let Ok(parent) = MailboxTask::new(PARENT_ID) {
                *lock(&self.parent) = broker.register_task(parent).ok();
            }
            *lock(&self.broker) = Some(broker);
            let restored = std::mem::take(&mut *lock(&self.restore));
            self.restore_tasks(restored);
        }
    }

    /// Registers the hook called (without blocking) whenever task state changes, so the session can save a
    /// snapshot. Later calls are ignored.
    pub(crate) fn set_on_change(&self, hook: Box<dyn Fn() + Send + Sync>) {
        let _ = self.on_change.set(hook);
    }

    fn changed(&self) {
        self.dirty.store(true, Ordering::Release);
        if let Some(hook) = self.on_change.get() {
            hook();
        }
    }

    /// Task state changed since the last snapshot was taken.
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    /// Starts a task. Returns its id; the rows follow on the session event stream.
    pub fn start(self: &Arc<Self>, request: TaskStart) -> Result<String, TaskError> {
        let bound = self.bound.get().ok_or(TaskError::Unavailable)?;
        let brief = request.brief.trim().to_owned();
        if brief.is_empty() {
            return Err(TaskError::EmptyBrief);
        }
        if brief.chars().count() > MAX_BRIEF_CHARS {
            return Err(TaskError::BriefTooLong { max: MAX_BRIEF_CHARS });
        }
        let host = bound.host.upgrade().ok_or(TaskError::Unavailable)?;
        if request.role == Role::Implement && !host.writes_allowed() {
            return Err(TaskError::WriteDenied);
        }
        let title = request
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| brief.lines().next().unwrap_or("task"))
            .chars()
            .filter(|c| !c.is_control())
            .take(TITLE_CHARS)
            .collect::<String>();
        let title = if title.trim().is_empty() {
            "task".to_owned()
        } else {
            title
        };
        let model = host.model().to_owned();
        let provider = host.spec().provider.clone();

        let n = self.next_task.fetch_add(1, Ordering::Relaxed) + 1;
        let id_text = format!("task-{n}");
        let id = TaskId::new(&id_text).map_err(storage)?;
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (done_tx, _) = watch::channel(false);
        {
            let mut inner = lock(&self.inner);
            let running = inner.tasks.values().filter(|t| !t.phase.is_terminal()).count();
            if running >= self.limits.max_concurrent {
                return Err(TaskError::TooManyRunning {
                    max: self.limits.max_concurrent,
                });
            }
            let broker = lock(&self.broker);
            let broker = broker.as_ref().ok_or(TaskError::Unavailable)?;
            let mailbox_id = MailboxTask::new(&id_text).map_err(|e| TaskError::Storage(e.to_string()))?;
            let mailbox = broker
                .register_task(mailbox_id)
                .map_err(|e| TaskError::Storage(e.to_string()))?;
            inner.tasks.insert(
                id_text.clone(),
                TaskMeta {
                    id: id.clone(),
                    role: request.role,
                    title,
                    model,
                    provider,
                    attempt: AttemptId::new("attempt-1").map_err(storage)?,
                    phase: Phase::Queued,
                    budget: Budget {
                        reserved_tokens: self.limits.reserved_tokens,
                        ..Budget::default()
                    },
                    report: None,
                    cancel: cancel_tx,
                    done: done_tx,
                    mailbox: Some(mailbox),
                    ws: None,
                },
            );
            inner.order.push(id_text.clone());
        }
        if let Err(error) = self.record(&id_text, RecordKind::Transition, Phase::Queued, None) {
            self.forget(&id_text);
            return Err(error);
        }
        let board = Arc::clone(self);
        let task_id = id_text.clone();
        bound
            .rt
            .spawn(async move { board.run(task_id, host, brief, cancel_rx).await });
        Ok(id_text)
    }

    /// Asks a task to stop. Returns whether the task was still running; cancelling an ended task is `Ok(false)`.
    pub fn cancel(&self, id: &str) -> Result<bool, TaskError> {
        let inner = lock(&self.inner);
        let task = inner
            .tasks
            .get(id)
            .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
        if task.phase.is_terminal() {
            return Ok(false);
        }
        task.cancel.send_replace(true);
        Ok(true)
    }

    /// Session shutdown: cancels every running task and removes the workspaces of ended tasks, except those
    /// holding a result that was not applied. A running task removes its own workspace when it ends.
    pub(crate) fn cancel_all(&self) {
        self.closing.store(true, Ordering::Release);
        let mut stale = Vec::new();
        for task in lock(&self.inner).tasks.values() {
            if !task.phase.is_terminal() {
                task.cancel.send_replace(true);
            } else if let Some(ws) = task.ws.as_ref()
                && matches!(ws.state, WorkspaceState::Applied | WorkspaceState::Clean)
            {
                stale.push((ws.checkout.checkout.clone(), ws.checkout.git_top.clone()));
            }
        }
        for (checkout, top) in stale {
            let _ = worktree::remove(&checkout, top.as_deref());
        }
    }

    /// Every task of the session, in start order, with its latest row.
    pub fn list(&self) -> Result<Vec<TaskSummary>, TaskError> {
        let bound = self.bound.get().ok_or(TaskError::Unavailable)?;
        let inner = lock(&self.inner);
        let mut query = TaskQuery::new(bound.session.clone());
        query.order = Order::SeqAsc;
        query.limit = HISTORY_PAGE;
        let mut out = Vec::new();
        loop {
            let page = inner.history.tasks(&query).map_err(storage)?;
            for record in page.records {
                let task = inner.tasks.get(record.task_id.as_str());
                let report = task.and_then(|t| t.report.clone());
                let workspace = task.and_then(TaskMeta::workspace_view);
                out.push(TaskSummary {
                    task_id: record.task_id.as_str().to_owned(),
                    latest: record,
                    report,
                    workspace,
                });
            }
            match page.next_seq {
                Some(next) => query.after = Some(next),
                None => break,
            }
        }
        // `tasks` orders by the latest row; present in start order, which is stable while rows arrive.
        out.sort_by_key(|summary| {
            summary
                .task_id
                .strip_prefix("task-")
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(u64::MAX)
        });
        Ok(out)
    }

    /// The full row log of one task, oldest first.
    pub fn history(&self, id: &str) -> Result<Vec<HistoryRecord>, TaskError> {
        let bound = self.bound.get().ok_or(TaskError::Unavailable)?;
        let inner = lock(&self.inner);
        if !inner.tasks.contains_key(id) {
            return Err(TaskError::UnknownTask(id.to_owned()));
        }
        let mut query = Query::new(bound.session.clone());
        query.task_id = Some(TaskId::new(id).map_err(storage)?);
        query.limit = HISTORY_PAGE;
        let mut out = Vec::new();
        loop {
            let page = inner.history.query(&query).map_err(storage)?;
            out.extend(page.records);
            match page.next_seq {
                Some(next) => query.after = Some(next),
                None => break,
            }
        }
        Ok(out)
    }

    /// The task's final answer, once it ended with one.
    pub fn report(&self, id: &str) -> Result<Option<String>, TaskError> {
        let inner = lock(&self.inner);
        let task = inner
            .tasks
            .get(id)
            .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
        Ok(task.report.clone())
    }

    /// Waits until the task ends or `timeout` passes, then returns its summary.
    pub async fn wait(&self, id: &str, timeout: Duration) -> Result<TaskSummary, TaskError> {
        let mut done = {
            let inner = lock(&self.inner);
            let task = inner
                .tasks
                .get(id)
                .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
            task.done.subscribe()
        };
        if !*done.borrow_and_update() {
            let _ = tokio::time::timeout(timeout, done.changed()).await;
        }
        self.summary(id)
    }

    /// The latest state of one task.
    pub fn summary(&self, id: &str) -> Result<TaskSummary, TaskError> {
        self.list()?
            .into_iter()
            .find(|summary| summary.task_id == id)
            .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))
    }

    // ---- runner ---------------------------------------------------------------------------------------

    async fn run(self: Arc<Self>, id: String, host: Arc<AgentHost>, brief: String, mut cancel: watch::Receiver<bool>) {
        let role = lock(&self.inner).tasks.get(&id).map(|t| t.role);
        let Some(role) = role else { return };
        if *cancel.borrow() {
            self.finish(&id, Phase::Cancelled, Some("cancelled before it started".into()));
            return;
        }
        self.step(&id, Phase::Starting, None);
        let log = Arc::new(Mutex::new(ChangeLog::new()));
        let build_host = Arc::clone(&host);
        let build_id = id.clone();
        let build_log = Arc::clone(&log);
        let built = tokio::task::spawn_blocking(move || build_child(&build_host, role, &build_id, build_log)).await;
        let mut agent = match built {
            Ok(Ok((agent, checkout))) => {
                if let Some(checkout) = checkout {
                    self.set_workspace(&id, checkout, log);
                }
                agent
            }
            Ok(Err(error)) => return self.finish(&id, Phase::Failed, Some(error)),
            Err(error) => return self.finish(&id, Phase::Failed, Some(format!("build the subagent: {error}"))),
        };
        if *cancel.borrow() {
            self.end_workspace(&id);
            self.finish(&id, Phase::Cancelled, Some("cancelled before it started".into()));
            return;
        }
        self.step(&id, Phase::Running, None);

        let mailbox = lock(&self.inner).tasks.get(&id).and_then(|t| t.mailbox.clone());
        let mut inbox: Vec<(MessageId, String)> = Vec::new();
        let mut mailbox_tick = tokio::time::interval(MAILBOX_POLL);
        let handle = agent.handle();
        let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
        let run = agent.run(brief, &tx);
        tokio::pin!(run);
        let reserved = self.limits.reserved_tokens;
        let mut report = String::new();
        let mut spent = 0u64;
        let mut cancelling = false;
        let mut over_budget = false;
        let mut retry = tokio::time::interval(CANCEL_RETRY);
        let summary = loop {
            tokio::select! {
                summary = &mut run => break summary,
                Some(event) = rx.recv() => match event {
                    AgentEvent::TextDelta(text) => report.push_str(&text),
                    AgentEvent::ToolStarted { .. } => report.clear(),
                    AgentEvent::Usage { usage, .. } => {
                        spent = spent.saturating_add(usage_tokens(&usage));
                        self.usage(&id, spent);
                        if spent >= reserved && !over_budget {
                            over_budget = true;
                            cancelling = true;
                            self.step(&id, Phase::Cancelling, Some("token budget exhausted".into()));
                            handle.cancel();
                        }
                    }
                    _ => {}
                },
                changed = cancel.changed(), if !cancelling => {
                    if changed.is_ok() && *cancel.borrow() {
                        cancelling = true;
                        self.step(&id, Phase::Cancelling, None);
                        handle.cancel();
                    }
                }
                _ = retry.tick(), if cancelling => handle.cancel(),
                _ = mailbox_tick.tick(), if !cancelling => {
                    if let Some(mailbox) = &mailbox {
                        pump_mailbox(mailbox, &handle, &mut inbox);
                    }
                }
            }
        };
        while let Ok(event) = rx.try_recv() {
            match event {
                AgentEvent::TextDelta(text) => report.push_str(&text),
                AgentEvent::ToolStarted { .. } => report.clear(),
                AgentEvent::Usage { usage, .. } => {
                    spent = spent.saturating_add(usage_tokens(&usage));
                    self.usage(&id, spent);
                    if spent >= reserved && !over_budget {
                        over_budget = true;
                        self.step(&id, Phase::Cancelling, Some("token budget exhausted".into()));
                    }
                }
                _ => {}
            }
        }
        let report = bounded(report.trim(), MAX_REPORT_CHARS);
        let (phase, reason) = if over_budget {
            (Phase::Failed, Some("token budget exhausted".to_owned()))
        } else if cancelling {
            (Phase::Cancelled, None)
        } else {
            match &summary.reason {
                FinishReason::Done => (Phase::Succeeded, None),
                FinishReason::Interrupted => (Phase::Cancelled, None),
                FinishReason::Budget(kind) => (Phase::Failed, Some(format!("budget reached: {kind:?}"))),
                FinishReason::Refused => (Phase::Failed, Some("the model refused".to_owned())),
                FinishReason::Truncated => (Phase::Failed, Some("the response was truncated".to_owned())),
                FinishReason::NeedsUser(why) => (Phase::Failed, Some(format!("needs the user: {why}"))),
                FinishReason::Error(why) => (Phase::Failed, Some(why.clone())),
            }
        };
        self.end_workspace(&id);
        if phase == Phase::Succeeded && !report.is_empty() {
            self.publish_report(&id, report);
        }
        self.finish(&id, phase, reason);
    }

    // ---- implement workspaces -------------------------------------------------------------------------

    fn set_workspace(&self, id: &str, checkout: Checkout, log: Arc<Mutex<ChangeLog>>) {
        let view = {
            let mut inner = lock(&self.inner);
            let Some(task) = inner.tasks.get_mut(id) else { return };
            task.ws = Some(WsMeta {
                checkout,
                state: WorkspaceState::Active,
                log,
                net: Vec::new(),
            });
            task.workspace_view()
        };
        if let Some(view) = view {
            self.send(id, TaskEvent::Workspace(Box::new(view)));
        }
        self.changed();
    }

    /// The child stopped: fixes the net changes and decides what happens to the workspace. One without changes is
    /// removed at once; one with an unapplied result is kept, also at shutdown.
    fn end_workspace(&self, id: &str) {
        let (view, removal) = {
            let mut inner = lock(&self.inner);
            let Some(task) = inner.tasks.get_mut(id) else { return };
            let Some(ws) = task.ws.as_mut() else { return };
            if ws.state != WorkspaceState::Active {
                return;
            }
            let changes = crate::capture::lock(&ws.log).project();
            ws.net = net_changes(&format!("{APPLY_PREFIX}{id}"), &changes);
            ws.state = if ws.net.is_empty() {
                WorkspaceState::Clean
            } else {
                WorkspaceState::Pending
            };
            let removal = (ws.state == WorkspaceState::Clean)
                .then(|| (ws.checkout.checkout.clone(), ws.checkout.git_top.clone()));
            (task.workspace_view(), removal)
        };
        if let Some((checkout, top)) = removal {
            let _ = worktree::remove(&checkout, top.as_deref());
        }
        if let Some(view) = view {
            self.send(id, TaskEvent::Workspace(Box::new(view)));
        }
        self.changed();
    }

    /// Brings the net changes of a succeeded `implement` task into the parent workspace and its change log
    /// (call id `apply-<task id>`), so `undo_call` can take them back. Never merges on its own.
    ///
    /// Refuses with [`TaskError::Conflict`] when a parent file no longer matches what the task started from;
    /// nothing is written then.
    pub fn apply(&self, id: &str, host: &AgentHost) -> Result<ApplyReport, TaskError> {
        let net = {
            let mut inner = lock(&self.inner);
            let task = inner
                .tasks
                .get_mut(id)
                .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
            if task.role != Role::Implement {
                return Err(TaskError::NotImplement(id.to_owned()));
            }
            if !task.phase.is_terminal() {
                return Err(TaskError::StillRunning(id.to_owned()));
            }
            let succeeded = task.phase == Phase::Succeeded;
            let ws = task
                .ws
                .as_mut()
                .ok_or_else(|| TaskError::NothingToApply(id.to_owned()))?;
            match ws.state {
                WorkspaceState::Applied => return Err(TaskError::AlreadyApplied(id.to_owned())),
                WorkspaceState::Discarded => return Err(TaskError::AlreadyDiscarded(id.to_owned())),
                WorkspaceState::Active => return Err(TaskError::StillRunning(id.to_owned())),
                WorkspaceState::Clean => return Err(TaskError::NothingToApply(id.to_owned())),
                WorkspaceState::Pending => {}
            }
            if !succeeded {
                return Err(TaskError::NotSucceeded(id.to_owned()));
            }
            // Claimed under the lock: a second apply sees `Applied`.
            ws.state = WorkspaceState::Applied;
            ws.net.clone()
        };
        if let Err(error) = write_into(host.root(), &net) {
            if let Some(ws) = lock(&self.inner).tasks.get_mut(id).and_then(|t| t.ws.as_mut()) {
                ws.state = WorkspaceState::Pending;
            }
            return Err(error);
        }
        {
            let mut log = crate::capture::lock(host.change_log());
            for change in &net {
                log.record(change.clone());
            }
        }
        let view = lock(&self.inner).tasks.get(id).and_then(TaskMeta::workspace_view);
        if let Some(view) = view {
            self.send(id, TaskEvent::Workspace(Box::new(view)));
        }
        self.changed();
        Ok(ApplyReport {
            task_id: id.to_owned(),
            call_id: format!("{APPLY_PREFIX}{id}"),
            files: net.iter().map(file_of).collect(),
        })
    }

    /// Removes an `implement` task's workspace and drops its changes. After an apply the parent keeps what was
    /// applied. A task that never made a workspace has nothing to discard.
    pub fn discard(&self, id: &str) -> Result<(), TaskError> {
        let (checkout, top) = {
            let inner = lock(&self.inner);
            let task = inner
                .tasks
                .get(id)
                .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
            if task.role != Role::Implement {
                return Err(TaskError::NotImplement(id.to_owned()));
            }
            if !task.phase.is_terminal() {
                return Err(TaskError::StillRunning(id.to_owned()));
            }
            let Some(ws) = task.ws.as_ref() else { return Ok(()) };
            if ws.state == WorkspaceState::Discarded {
                return Err(TaskError::AlreadyDiscarded(id.to_owned()));
            }
            (ws.checkout.checkout.clone(), ws.checkout.git_top.clone())
        };
        worktree::remove(&checkout, top.as_deref()).map_err(TaskError::Worktree)?;
        let view = {
            let mut inner = lock(&self.inner);
            let Some(ws) = inner.tasks.get_mut(id).and_then(|t| t.ws.as_mut()) else {
                return Ok(());
            };
            if ws.state != WorkspaceState::Applied {
                ws.state = WorkspaceState::Discarded;
                ws.net.clear();
            }
            inner.tasks.get(id).and_then(TaskMeta::workspace_view)
        };
        if let Some(view) = view {
            self.send(id, TaskEvent::Workspace(Box::new(view)));
        }
        self.changed();
        Ok(())
    }

    /// Workspaces still on disk with a result that was not applied, as `(task id, workspace)`.
    pub fn kept_workspaces(&self) -> Vec<(String, TaskWorkspace)> {
        let inner = lock(&self.inner);
        inner
            .order
            .iter()
            .filter_map(|id| {
                let view = inner.tasks.get(id)?.workspace_view()?;
                (view.state == WorkspaceState::Pending).then(|| (id.clone(), view))
            })
            .collect()
    }

    // ---- steering -------------------------------------------------------------------------------------

    /// Sends `text` to a running task. It travels through the task's mailbox and the child reads it at its next
    /// turn boundary, after its current tool results, the way a session steer reaches the agent.
    pub fn steer(&self, id: &str, text: &str) -> Result<(), TaskError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(TaskError::EmptySteer);
        }
        if text.chars().count() > MAX_STEER_CHARS {
            return Err(TaskError::SteerTooLong { max: MAX_STEER_CHARS });
        }
        self.bound.get().ok_or(TaskError::Unavailable)?;
        let phase = lock(&self.inner)
            .tasks
            .get(id)
            .map(|t| t.phase)
            .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
        if phase.is_terminal() {
            return Err(TaskError::NotRunning(id.to_owned()));
        }
        let parent = lock(&self.parent).clone().ok_or(TaskError::Unavailable)?;
        let key = ClientKey::new(format!("steer-{}", self.next_steer.fetch_add(1, Ordering::Relaxed) + 1))
            .map_err(storage)?;
        let to = MailboxTask::new(id).map_err(storage)?;
        let sent = parent.request(SendRequest {
            key,
            to,
            payload: RequestPayload::Offer { text: text.to_owned() },
            blocking: false,
            deadline_ms: None,
        });
        if let Err(error) = sent {
            let ended = lock(&self.inner).tasks.get(id).is_none_or(|t| t.phase.is_terminal());
            return Err(if ended {
                TaskError::NotRunning(id.to_owned())
            } else {
                storage(error)
            });
        }
        // Acknowledgements of earlier steers arrive in the parent's inbox; drop them.
        if let Ok(items) = parent.poll(16) {
            let ids: Vec<MessageId> = items.iter().map(|d| d.id).collect();
            let _ = parent.ack(&ids);
        }
        let now = lock(&self.inner).tasks.get(id).map(|t| t.phase);
        if let Some(phase) = now {
            let _ = self.record(id, RecordKind::Annotation, phase, Some(format!("steer: {text}")));
        }
        Ok(())
    }

    // ---- persistence ----------------------------------------------------------------------------------

    /// Exports every task for a session snapshot: transition and annotation rows (usage samples are not kept),
    /// the report and, for `implement` tasks, the workspace result.
    pub fn to_snapshot(&self) -> Vec<TaskSnapshot> {
        self.dirty.store(false, Ordering::Release);
        let order = lock(&self.inner).order.clone();
        let mut out = Vec::new();
        for id in order {
            let Ok(rows) = self.history(&id) else { continue };
            let inner = lock(&self.inner);
            let Some(task) = inner.tasks.get(&id) else { continue };
            let rows = rows
                .into_iter()
                .filter(|r| r.kind != RecordKind::Usage)
                .map(|r| TaskRowSnapshot {
                    seq: r.seq.get(),
                    event_key: r.event_key.as_str().to_owned(),
                    attempt: r.attempt_id.as_str().to_owned(),
                    recorded_at_ms: r.recorded_at_ms,
                    kind: r.kind.as_str().to_owned(),
                    phase: r.phase.as_str().to_owned(),
                    sandbox: r.sandbox.as_str().to_owned(),
                    checks: r.checks.as_str().to_owned(),
                    branch: r.branch,
                    reserved_tokens: r.budget.reserved_tokens,
                    spent_tokens: r.budget.spent_tokens,
                    reason: r.reason,
                })
                .collect();
            out.push(TaskSnapshot {
                id: id.clone(),
                role: task.role.as_str().to_owned(),
                title: task.title.clone(),
                model: Some(task.model.clone()),
                provider: Some(task.provider.clone()),
                report: task.report.clone(),
                rows,
                workspace: task.ws.as_ref().map(|ws| TaskWorkspaceSnapshot {
                    path: ws.checkout.root.clone(),
                    checkout: ws.checkout.checkout.clone(),
                    git_top: ws.checkout.git_top.clone(),
                    kind: ws.checkout.kind,
                    branch: ws.checkout.branch.clone(),
                    base_commit: ws.checkout.base_commit.clone(),
                    state: ws.state,
                    changes: ws.net.iter().map(ChangeRecord::from).collect(),
                }),
            });
        }
        out
    }

    /// Restores tasks from a snapshot (resume). Applied when the board is bound to its session. A task that was
    /// not finished comes back `failed` with an interrupted reason; its workspace is removed.
    pub(crate) fn install(&self, tasks: Vec<TaskSnapshot>) {
        if self.bound.get().is_some() {
            self.restore_tasks(tasks);
        } else {
            *lock(&self.restore) = tasks;
        }
    }

    fn restore_tasks(&self, tasks: Vec<TaskSnapshot>) {
        let Some(bound) = self.bound.get() else { return };
        let mut rows: Vec<(u64, usize, usize)> = Vec::new();
        let mut max_task = 0u64;
        let mut max_key = 0u64;
        let mut valid: Vec<bool> = Vec::new();
        {
            let mut inner = lock(&self.inner);
            for (ti, snap) in tasks.iter().enumerate() {
                let meta = TaskId::new(&snap.id)
                    .ok()
                    .zip(Role::parse(&snap.role))
                    .map(|(id, role)| {
                        let (cancel, _) = watch::channel(false);
                        let (done, _) = watch::channel(true);
                        let attempt = snap
                            .rows
                            .first()
                            .and_then(|r| AttemptId::new(&r.attempt).ok())
                            .or_else(|| AttemptId::new("attempt-1").ok());
                        attempt.map(|attempt| TaskMeta {
                            id,
                            role,
                            title: snap.title.clone(),
                            model: snap.model.clone().unwrap_or_default(),
                            provider: snap.provider.clone().unwrap_or_default(),
                            attempt,
                            phase: Phase::Queued,
                            budget: Budget::default(),
                            report: snap.report.clone(),
                            cancel,
                            done,
                            mailbox: None,
                            ws: None,
                        })
                    });
                let Some(Some(meta)) = meta else {
                    valid.push(false);
                    continue;
                };
                valid.push(true);
                if let Some(n) = snap.id.strip_prefix("task-").and_then(|n| n.parse::<u64>().ok()) {
                    max_task = max_task.max(n);
                }
                for (ri, row) in snap.rows.iter().enumerate() {
                    rows.push((row.seq, ti, ri));
                    if let Some(n) = row.event_key.rsplit('.').next().and_then(|n| n.parse::<u64>().ok()) {
                        max_key = max_key.max(n);
                    }
                }
                inner.order.push(snap.id.clone());
                inner.tasks.insert(snap.id.clone(), meta);
            }
            rows.sort_unstable();
            for (_, ti, ri) in rows {
                let snap = &tasks[ti];
                if !valid[ti] {
                    continue;
                }
                let row = &snap.rows[ri];
                let Some(task) = inner.tasks.get(&snap.id) else {
                    continue;
                };
                let Some(draft) = draft_of(task, row) else { continue };
                if let Ok(appended) = inner.history.append(&bound.session, draft)
                    && let Some(task) = inner.tasks.get_mut(&snap.id)
                {
                    task.phase = appended.record.phase;
                    task.budget = appended.record.budget;
                    task.attempt = appended.record.attempt_id.clone();
                }
            }
        }
        self.next_task.fetch_max(max_task, Ordering::Relaxed);
        self.next_key.fetch_max(max_key, Ordering::Relaxed);
        for (ti, snap) in tasks.into_iter().enumerate() {
            if !valid[ti] {
                continue;
            }
            let open = lock(&self.inner)
                .tasks
                .get(&snap.id)
                .is_some_and(|t| !t.phase.is_terminal());
            if open {
                let _ = self.record(
                    &snap.id,
                    RecordKind::Transition,
                    Phase::Failed,
                    Some(INTERRUPTED_REASON.to_owned()),
                );
            }
            let Some(saved) = snap.workspace else { continue };
            let checkout = Checkout {
                root: saved.path,
                checkout: saved.checkout,
                git_top: saved.git_top,
                kind: saved.kind,
                branch: saved.branch,
                base_commit: saved.base_commit,
            };
            let mut state = saved.state;
            let mut net: Vec<UncommittedChange> = saved.changes.iter().filter_map(|c| c.decode().ok()).collect();
            if open || state == WorkspaceState::Active {
                // A running task's edits were never recorded; its workspace is of no use.
                let _ = worktree::remove(&checkout.checkout, checkout.git_top.as_deref());
                state = WorkspaceState::Discarded;
                net.clear();
            }
            if let Some(task) = lock(&self.inner).tasks.get_mut(&snap.id) {
                task.ws = Some(WsMeta {
                    checkout,
                    state,
                    log: Arc::new(Mutex::new(ChangeLog::new())),
                    net,
                });
            }
        }
    }

    fn publish_report(&self, id: &str, text: String) {
        {
            let mut inner = lock(&self.inner);
            if let Some(task) = inner.tasks.get_mut(id) {
                task.report = Some(text.clone());
            }
        }
        self.send(id, TaskEvent::Report { text });
    }

    /// Appends a non-terminal transition. A rejected row is dropped: history stays valid and the task goes on.
    fn step(&self, id: &str, phase: Phase, reason: Option<String>) {
        let _ = self.record(id, RecordKind::Transition, phase, reason);
    }

    fn usage(&self, id: &str, spent: u64) {
        {
            let mut inner = lock(&self.inner);
            if let Some(task) = inner.tasks.get_mut(id) {
                task.budget.spent_tokens = spent.min(task.budget.reserved_tokens);
            }
        }
        let phase = lock(&self.inner).tasks.get(id).map(|t| t.phase);
        if let Some(phase) = phase {
            let _ = self.record(id, RecordKind::Usage, phase, None);
        }
    }

    /// Ends the task: the terminal row (walking through `cancelling` when the phase graph needs it), then the
    /// mailbox revocation and the waiters.
    fn finish(&self, id: &str, phase: Phase, reason: Option<String>) {
        if self.record(id, RecordKind::Transition, phase, reason.clone()).is_err() {
            // The graph refused the direct step; close through `failed`, which every open phase allows.
            let _ = self.record(id, RecordKind::Transition, Phase::Failed, reason);
        }
        let done = lock(&self.inner).tasks.get(id).map(|task| task.done.clone());
        if let Some(broker) = lock(&self.broker).as_ref()
            && let Ok(mailbox_id) = MailboxTask::new(id)
        {
            let _ = broker.retire_task(&mailbox_id);
        }
        if let Some(done) = done {
            done.send_replace(true);
        }
    }

    fn forget(&self, id: &str) {
        let mut inner = lock(&self.inner);
        inner.tasks.remove(id);
        inner.order.retain(|t| t != id);
    }

    fn record(&self, id: &str, kind: RecordKind, phase: Phase, reason: Option<String>) -> Result<(), TaskError> {
        let bound = self.bound.get().ok_or(TaskError::Unavailable)?;
        let mut inner = lock(&self.inner);
        let task = inner
            .tasks
            .get(id)
            .ok_or_else(|| TaskError::UnknownTask(id.to_owned()))?;
        let key = self.next_key.fetch_add(1, Ordering::Relaxed) + 1;
        let draft = Draft {
            event_key: EventKey::new(format!("{id}.{key}")).map_err(storage)?,
            task_id: task.id.clone(),
            attempt_id: task.attempt.clone(),
            recorded_at_ms: now_ms(),
            kind,
            phase,
            role: task.role,
            title: task.title.clone(),
            model: Some(task.model.clone()),
            provider: Some(task.provider.clone()),
            sandbox: Sandbox::Off,
            branch: None,
            checks: Checks::None,
            budget: task.budget,
            transcript_ref: None,
            diff_ref: None,
            reason: reason.map(|r| bounded(&r.replace(char::is_control, " "), 500)),
        };
        let appended = inner.history.append(&bound.session, draft).map_err(storage)?;
        if let Some(task) = inner.tasks.get_mut(id) {
            task.phase = appended.record.phase;
        }
        // Published under the lock so rows reach the stream in `seq` order.
        let _ = bound.events.send(SessionEvent::Task {
            task_id: id.to_owned(),
            event: TaskEvent::Record(Box::new(appended.record)),
        });
        drop(inner);
        if kind == RecordKind::Transition {
            self.changed();
        }
        Ok(())
    }

    fn send(&self, id: &str, event: TaskEvent) {
        if let Some(bound) = self.bound.get() {
            let _inner = lock(&self.inner);
            let _ = bound.events.send(SessionEvent::Task {
                task_id: id.to_owned(),
                event,
            });
        }
    }
}

fn usage_tokens(usage: &mc_tokens::Usage) -> u64 {
    u64::from(usage.input) + u64::from(usage.cache_write) + u64::from(usage.output) + u64::from(usage.reasoning)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn storage(error: impl fmt::Display) -> TaskError {
    TaskError::Storage(error.to_string())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn bounded(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// History and mailbox ids allow `[A-Za-z0-9._:-]` up to 64 bytes.
fn sanitize_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "session".to_owned()
    } else {
        cleaned
    }
}

// ---- the model's `task` tool ---------------------------------------------------------------------

const TASK_DESCRIPTION: &str = "Run a subagent in a fresh context. \
start {\"a\":\"start\",\"brief\":\"...\",\"role\":\"explore|review|implement\"} returns an id; \
explore and review are read-only; implement edits an isolated copy and the user applies its result. \
wait {\"a\":\"wait\",\"id\":\"task-1\",\"secs\":60} returns its report; \
steer {\"a\":\"steer\",\"id\":\"task-1\",\"text\":\"...\"} sends a running task a message; status and cancel take {\"a\",\"id\"}.";

/// Default and largest `wait` timeout, in seconds.
const WAIT_DEFAULT_SECS: u64 = 60;
const WAIT_MAX_SECS: u64 = 600;

/// The `task` tool: `start`, `wait`, `status` and `cancel` over a [`TaskBoard`]. Registered for sessions only.
pub(crate) struct TaskTool {
    board: Arc<TaskBoard>,
}

impl TaskTool {
    pub(crate) fn new(board: Arc<TaskBoard>) -> Self {
        Self { board }
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn name(&self) -> &str {
        "task"
    }

    fn description(&self) -> &str {
        TASK_DESCRIPTION
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "a": {"type": "string", "enum": ["start", "wait", "status", "cancel", "steer"]},
                "brief": {"type": "string"},
                "role": {"type": "string", "enum": ["explore", "review", "implement"]},
                "id": {"type": "string"},
                "text": {"type": "string"},
                "secs": {"type": "integer", "minimum": 0, "maximum": WAIT_MAX_SECS}
            },
            "required": ["a"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value, ctx: ToolCtx) -> ToolResult {
        if ctx.cancel.is_cancelled() {
            return ToolResult::error("task cancelled before it started");
        }
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let action = text("a").unwrap_or("");
        let outcome = match action {
            "start" => {
                let Some(brief) = text("brief") else {
                    return ToolResult::error("task start needs a brief");
                };
                let role = match text("role").unwrap_or("explore") {
                    "explore" => Role::Explore,
                    "review" => Role::Review,
                    "implement" => Role::Implement,
                    other => {
                        return ToolResult::error(format!("unknown role `{other}`; use explore, review or implement"));
                    }
                };
                self.board
                    .start(TaskStart::new(role, brief))
                    .map(|id| format!("started {id}"))
            }
            "wait" | "status" | "cancel" | "steer" => {
                let Some(id) = text("id") else {
                    return ToolResult::error(format!("task {action} needs an id"));
                };
                match action {
                    "steer" => {
                        let Some(message) = text("text") else {
                            return ToolResult::error("task steer needs text");
                        };
                        self.board.steer(id, message).map(|()| format!("{id}: steer sent"))
                    }
                    "cancel" => self.board.cancel(id).map(|running| {
                        if running {
                            format!("{id}: cancelling")
                        } else {
                            format!("{id}: already ended")
                        }
                    }),
                    "status" => self.board.summary(id).map(|s| render(&s)),
                    _ => {
                        let secs = args
                            .get("secs")
                            .and_then(Value::as_u64)
                            .unwrap_or(WAIT_DEFAULT_SECS)
                            .min(WAIT_MAX_SECS);
                        tokio::select! {
                            summary = self.board.wait(id, Duration::from_secs(secs)) => summary.map(|s| render(&s)),
                            () = ctx.cancel.cancelled() => return ToolResult::error("task wait cancelled"),
                        }
                    }
                }
            }
            other => return ToolResult::error(format!("unknown task action `{other}`")),
        };
        match outcome {
            Ok(text) => ToolResult::ok(text),
            Err(error) => ToolResult::error(error.to_string()),
        }
    }
}

fn render(summary: &TaskSummary) -> String {
    let record = &summary.latest;
    let mut out = format!(
        "{}: {} ({} tokens)",
        summary.task_id, record.phase, record.budget.spent_tokens
    );
    if let Some(reason) = &record.reason {
        out.push_str(" - ");
        out.push_str(reason);
    }
    if let Some(report) = &summary.report {
        out.push('\n');
        out.push_str(report);
    }
    if let Some(ws) = &summary.workspace {
        out.push_str(&format!(
            "\nworkspace: {} ({:?}, {:?})",
            ws.path.display(),
            ws.kind,
            ws.state
        ));
        if let Some(branch) = &ws.branch {
            out.push_str(&format!(" based on {branch}"));
        }
        if let Some(commit) = &ws.base_commit {
            out.push_str(&format!(" @ {}", commit.chars().take(12).collect::<String>()));
        }
        if !ws.diff_summary.is_empty() {
            out.push('\n');
            out.push_str(&ws.diff_summary);
        }
        if ws.state == WorkspaceState::Pending {
            out.push_str("\nnot applied: the user decides whether to apply or discard it");
        }
    }
    out
}

// ---- implement helpers ------------------------------------------------------------------------------

/// What [`TaskBoard::apply`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyReport {
    pub task_id: String,
    /// The change-log call id of the applied files; pass it to `undo_call` to take them back.
    pub call_id: String,
    pub files: Vec<TaskFile>,
}

fn build_child(
    host: &AgentHost,
    role: Role,
    id: &str,
    log: Arc<Mutex<ChangeLog>>,
) -> Result<(mc_agent::Agent, Option<Checkout>), String> {
    if role != Role::Implement {
        let agent = host.build_child_agent(ChildSpec {
            review: role == Role::Review,
            checkout: None,
        })?;
        return Ok((agent, None));
    }
    let checkout = worktree::create(host.root(), id)?;
    let spec = ChildSpec {
        review: false,
        checkout: Some((checkout.root.clone(), log)),
    };
    match host.build_child_agent(spec) {
        Ok(agent) => Ok((agent, Some(checkout))),
        Err(error) => {
            let _ = worktree::remove(&checkout.checkout, checkout.git_top.as_deref());
            Err(error)
        }
    }
}

/// Hands mailbox requests to the running child as steers. A steer the agent cannot take yet (its loop has not
/// begun) waits in `inbox` for the next tick.
fn pump_mailbox(mailbox: &TaskHandle, handle: &mc_agent::AgentHandle, inbox: &mut Vec<(MessageId, String)>) {
    if let Ok(items) = mailbox.poll(8) {
        let mut ids = Vec::with_capacity(items.len());
        for delivery in items {
            ids.push(delivery.id);
            if let DeliveryBody::Request {
                payload: RequestPayload::Offer { text } | RequestPayload::Question { text },
                ..
            } = delivery.body
            {
                inbox.push((delivery.id, text));
            }
        }
        let _ = mailbox.ack(&ids);
    }
    inbox.retain(|(request, text)| {
        if !handle.steer(format!("Message from the parent session: {text}")) {
            return true;
        }
        if let Ok(key) = ClientKey::new(format!("ack-{}", request.get())) {
            let _ = mailbox.reply(key, *request, ReplyPayload::new(ReplyKind::Accept, "delivered"));
        }
        false
    });
}

/// The net effect of a change log per path: the first `before` and the last `after`, in order of first touch.
/// A rename becomes a delete and an add; a path that ends as it began is left out.
fn net_changes(call_id: &str, changes: &[UncommittedChange]) -> Vec<UncommittedChange> {
    struct Net {
        path: String,
        before: Option<FileSnapshot>,
        after: Option<FileSnapshot>,
    }
    fn slot<'a>(nets: &'a mut Vec<Net>, path: &str, before: Option<FileSnapshot>) -> &'a mut Net {
        let index = match nets.iter().position(|n| n.path == path) {
            Some(index) => index,
            None => {
                nets.push(Net {
                    path: path.to_owned(),
                    before,
                    after: None,
                });
                nets.len() - 1
            }
        };
        &mut nets[index]
    }
    let mut nets: Vec<Net> = Vec::new();
    for change in changes {
        if let Some(old) = &change.old_path
            && change.new_path.as_ref() != Some(old)
        {
            slot(&mut nets, old, change.before.clone()).after = None;
        }
        if let Some(new) = &change.new_path {
            let before = if change.old_path.as_ref() == Some(new) {
                change.before.clone()
            } else {
                None
            };
            slot(&mut nets, new, before).after = change.after.clone();
        }
    }
    nets.into_iter()
        .filter_map(|net| {
            let (kind, old, new) = match (&net.before, &net.after) {
                (None, Some(_)) => (ChangeKind::Added, None, Some(net.path.clone())),
                (Some(_), None) => (ChangeKind::Deleted, Some(net.path.clone()), None),
                (Some(before), Some(after)) if before.bytes != after.bytes => {
                    (ChangeKind::Modified, Some(net.path.clone()), Some(net.path.clone()))
                }
                _ => return None,
            };
            capture(
                CaptureRequest::new(call_id, "task", kind)
                    .paths(old, new)
                    .snapshots(net.before, net.after),
            )
            .ok()
        })
        .collect()
}

fn file_of(change: &UncommittedChange) -> TaskFile {
    TaskFile {
        path: change
            .new_path
            .clone()
            .or_else(|| change.old_path.clone())
            .unwrap_or_default(),
        status: match change.kind {
            ChangeKind::Added => "added",
            ChangeKind::Deleted => "deleted",
            _ => "modified",
        },
        added_lines: change.added_lines,
        removed_lines: change.removed_lines,
    }
}

fn summarize(files: &[TaskFile]) -> String {
    if files.is_empty() {
        return "no changes".to_owned();
    }
    let added: usize = files.iter().map(|f| f.added_lines).sum();
    let removed: usize = files.iter().map(|f| f.removed_lines).sum();
    let mut out = format!(
        "{} file{} changed, +{added} -{removed}",
        files.len(),
        if files.len() == 1 { "" } else { "s" }
    );
    for file in files {
        out.push_str(&format!(
            "\n{} {} (+{} -{})",
            file.status, file.path, file.added_lines, file.removed_lines
        ));
    }
    out
}

/// The nearest existing ancestor of `target` must lie inside `root` (no symlink or junction leads out).
fn confined(root: &Path, target: &Path) -> bool {
    let mut probe = Some(target);
    while let Some(path) = probe {
        if let Ok(real) = fs::canonicalize(path) {
            return real.starts_with(root);
        }
        probe = path.parent();
    }
    false
}

/// Writes `net` into `root`: every file must still match its `before` bytes (absent for an added file), else
/// nothing is written and the mismatching paths are named. A failed write puts back what was already written.
fn write_into(root: &Path, net: &[UncommittedChange]) -> Result<(), TaskError> {
    let real_root = fs::canonicalize(root).map_err(|e| TaskError::Worktree(format!("open the workspace: {e}")))?;
    type Step<'a> = (PathBuf, String, Option<Vec<u8>>, Option<&'a [u8]>);
    let mut plan: Vec<Step<'_>> = Vec::new();
    let mut conflicts = Vec::new();
    for change in net {
        let raw = change
            .new_path
            .as_deref()
            .or(change.old_path.as_deref())
            .ok_or_else(|| TaskError::Worktree("a change names no path".into()))?;
        let rel = mc_changes::workspace_relative(raw).map_err(|e| TaskError::Worktree(e.to_string()))?;
        let target = root.join(&rel);
        if !confined(&real_root, &target) {
            return Err(TaskError::Worktree(format!("`{rel}` leads outside the workspace")));
        }
        let current = match fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(TaskError::Worktree(format!("read {rel}: {error}"))),
        };
        let expected = change.before.as_ref().map(|b| b.bytes.as_slice());
        if !same_bytes(current.as_deref(), expected) {
            conflicts.push(rel.clone());
        }
        plan.push((target, rel, current, change.after.as_ref().map(|a| a.bytes.as_slice())));
    }
    if !conflicts.is_empty() {
        return Err(TaskError::Conflict { paths: conflicts });
    }
    let mut done = 0;
    let mut failure = None;
    for (target, rel, _, after) in &plan {
        let result = match after {
            Some(bytes) => target
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::write(target, bytes)),
            None => fs::remove_file(target),
        };
        if let Err(error) = result {
            failure = Some(format!("write {rel}: {error}"));
            break;
        }
        done += 1;
    }
    if let Some(message) = failure {
        for (target, _, before, _) in plan.iter().take(done + 1) {
            let _ = match before {
                Some(bytes) => fs::write(target, bytes),
                None => fs::remove_file(target),
            };
        }
        return Err(TaskError::Worktree(message));
    }
    Ok(())
}

fn draft_of(task: &TaskMeta, row: &TaskRowSnapshot) -> Option<Draft> {
    let reserved = row.reserved_tokens;
    Some(Draft {
        event_key: EventKey::new(&row.event_key).ok()?,
        task_id: task.id.clone(),
        attempt_id: AttemptId::new(&row.attempt).ok()?,
        recorded_at_ms: row.recorded_at_ms,
        kind: RecordKind::parse(&row.kind)?,
        phase: Phase::parse(&row.phase)?,
        role: task.role,
        title: task.title.clone(),
        model: Some(task.model.clone()),
        provider: Some(task.provider.clone()),
        sandbox: Sandbox::parse(&row.sandbox)?,
        branch: row.branch.clone(),
        checks: Checks::parse(&row.checks)?,
        budget: Budget {
            reserved_tokens: reserved,
            spent_tokens: row.spent_tokens.min(reserved),
            ..Budget::default()
        },
        transcript_ref: None,
        diff_ref: None,
        reason: row.reason.clone(),
    })
}

// ---- snapshot types ---------------------------------------------------------------------------------

/// One task as stored in a [`SessionSnapshot`](crate::SessionSnapshot).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSnapshot {
    pub id: String,
    /// `explore`, `review` or `implement`.
    pub role: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// The task's history rows (transitions and annotations), oldest first.
    pub rows: Vec<TaskRowSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<TaskWorkspaceSnapshot>,
}

/// One history row of a stored task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRowSnapshot {
    pub seq: u64,
    pub event_key: String,
    pub attempt: String,
    pub recorded_at_ms: u64,
    /// `transition` or `annotation`.
    pub kind: String,
    pub phase: String,
    pub sandbox: String,
    pub checks: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub reserved_tokens: u64,
    pub spent_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The stored workspace result of an `implement` task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskWorkspaceSnapshot {
    /// What the child's tools were rooted at.
    pub path: PathBuf,
    /// The directory removed on discard.
    pub checkout: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_top: Option<PathBuf>,
    pub kind: WorkspaceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    pub state: WorkspaceState,
    /// The net changes still to apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<ChangeRecord>,
}

impl TaskWorkspaceSnapshot {
    /// The display form of a stored workspace.
    pub(crate) fn view(&self) -> TaskWorkspace {
        let files: Vec<TaskFile> = self
            .changes
            .iter()
            .filter_map(|c| c.decode().ok())
            .map(|c| file_of(&c))
            .collect();
        let diff_summary = if self.state == WorkspaceState::Active {
            String::new()
        } else {
            summarize(&files)
        };
        TaskWorkspace {
            path: self.path.clone(),
            kind: self.kind,
            branch: self.branch.clone(),
            base_commit: self.base_commit.clone(),
            state: self.state,
            files,
            diff_summary,
        }
    }
}

impl TaskSnapshot {
    /// The task as one list row: the latest stored row, with an unfinished task shown as interrupted.
    pub(crate) fn latest_row(&self) -> Option<crate::desktop::TaskRow> {
        let last = self.rows.last()?;
        let mut phase = Phase::parse(&last.phase)?;
        let mut reason = last.reason.clone();
        if !phase.is_terminal() {
            phase = Phase::Failed;
            reason = Some(INTERRUPTED_REASON.to_owned());
        }
        let open_workspace = self
            .workspace
            .as_ref()
            .is_some_and(|w| w.state == WorkspaceState::Active);
        let mut workspace = self.workspace.as_ref().map(TaskWorkspaceSnapshot::view);
        if let Some(ws) = workspace
            .as_mut()
            .filter(|_| open_workspace || last.phase != phase.as_str())
        {
            ws.state = WorkspaceState::Discarded;
        }
        Some(crate::desktop::TaskRow {
            task_id: self.id.clone(),
            title: self.title.clone(),
            role: Role::parse(&self.role)?,
            phase,
            model: self.model.clone(),
            spent_tokens: last.spent_tokens,
            reserved_tokens: last.reserved_tokens,
            reason,
            report: self.report.clone(),
            workspace,
            seq: last.seq,
            records: self.rows.len(),
        })
    }
}

/// Equal bytes, or equal text apart from line endings: a checkout that converts CRLF (git `autocrlf`) must not
/// make every file look changed.
fn same_bytes(current: Option<&[u8]>, expected: Option<&[u8]>) -> bool {
    match (current, expected) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b || strip_cr(a) == strip_cr(b),
        _ => false,
    }
}

fn strip_cr(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().copied().filter(|b| *b != 13).collect()
}
