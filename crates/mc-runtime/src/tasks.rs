//! Subagent tasks for a session (PLAN.md §21.3, §7.8).
//!
//! A [`TaskBoard`] runs child agents through the standard `mc-agent` loop and records every phase change
//! and usage sample as an `mc-task-history` row. Each row is also published as
//! [`SessionEvent::Task`](crate::SessionEvent::Task), so a front-end follows the same stream it replays
//! from [`TaskBoard::history`]. Each task is registered with an `mc-task-mailbox` broker, which fixes its
//! identity and the per-session task cap; the broker revokes the task when it ends.
//!
//! Scope of this first slice: `explore` and `review` roles (read-only, plan-mode tools, no `run`, `ask`
//! or `task`, a private checklist), one attempt per task, history kept in memory, no steering. `implement`
//! needs an isolated worktree and is refused with [`TaskError::RoleUnavailable`].

use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use mc_agent::{AgentEvent, FinishReason, Tool, ToolCtx, ToolResult};
use mc_task_history::{
    AttemptId, Budget, Checks, Draft, EventKey, HistoryRecord, HistoryStore, MemoryHistory, Order, Phase, Query,
    RecordKind, Role, Sandbox, SessionId as HistorySession, TaskId, TaskQuery,
};
use mc_task_mailbox::{Broker, Config as BrokerConfig, SessionId as MailboxSession, TaskId as MailboxTask};
use serde_json::{Value, json};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
};

use crate::{host::AgentHost, session::SessionEvent};

/// Longest brief accepted, in characters.
pub const MAX_BRIEF_CHARS: usize = 8_000;
/// Longest report kept per task, in characters.
pub const MAX_REPORT_CHARS: usize = 4_000;
/// Rows returned by one [`TaskBoard::history`] call.
const HISTORY_PAGE: u32 = 100;
const TITLE_CHARS: usize = 60;
const CANCEL_RETRY: Duration = Duration::from_millis(10);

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
}

/// The latest state of one task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSummary {
    pub task_id: String,
    /// The latest history row.
    pub latest: HistoryRecord,
    /// The final answer, once the task ended with one.
    pub report: Option<String>,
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
    /// The role cannot run yet (`implement` needs worktree isolation).
    RoleUnavailable(Role),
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
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("subagents are not available in this session"),
            Self::EmptyBrief => f.write_str("the task brief is empty"),
            Self::BriefTooLong { max } => write!(f, "the task brief is longer than {max} characters"),
            Self::RoleUnavailable(role) => write!(f, "role `{role}` is not available yet (no worktree isolation)"),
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
            *lock(&self.broker) = Some(Broker::new(mailbox_session, BrokerConfig::default()));
        }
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
        if request.role == Role::Implement {
            return Err(TaskError::RoleUnavailable(Role::Implement));
        }
        let host = bound.host.upgrade().ok_or(TaskError::Unavailable)?;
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
            broker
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

    /// Cancels every running task (session shutdown).
    pub(crate) fn cancel_all(&self) {
        for task in lock(&self.inner).tasks.values() {
            if !task.phase.is_terminal() {
                task.cancel.send_replace(true);
            }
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
                let report = inner.tasks.get(record.task_id.as_str()).and_then(|t| t.report.clone());
                out.push(TaskSummary {
                    task_id: record.task_id.as_str().to_owned(),
                    latest: record,
                    report,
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
        let build_host = Arc::clone(&host);
        let built = tokio::task::spawn_blocking(move || build_host.build_child_agent(role == Role::Review)).await;
        let mut agent = match built {
            Ok(Ok(agent)) => agent,
            Ok(Err(error)) => return self.finish(&id, Phase::Failed, Some(error)),
            Err(error) => return self.finish(&id, Phase::Failed, Some(format!("build the subagent: {error}"))),
        };
        if *cancel.borrow() {
            self.finish(&id, Phase::Cancelled, Some("cancelled before it started".into()));
            return;
        }
        self.step(&id, Phase::Running, None);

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
        if phase == Phase::Succeeded && !report.is_empty() {
            self.publish_report(&id, report);
        }
        self.finish(&id, phase, reason);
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

const TASK_DESCRIPTION: &str = "Run a read-only subagent in a fresh context. \
start {\"a\":\"start\",\"brief\":\"...\",\"role\":\"explore|review\"} returns an id; \
wait {\"a\":\"wait\",\"id\":\"task-1\",\"secs\":60} returns its report; status and cancel take {\"a\",\"id\"}.";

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
                "a": {"type": "string", "enum": ["start", "wait", "status", "cancel"]},
                "brief": {"type": "string"},
                "role": {"type": "string", "enum": ["explore", "review"]},
                "id": {"type": "string"},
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
                    other => return ToolResult::error(format!("unknown role `{other}`; use explore or review")),
                };
                self.board
                    .start(TaskStart::new(role, brief))
                    .map(|id| format!("started {id}"))
            }
            "wait" | "status" | "cancel" => {
                let Some(id) = text("id") else {
                    return ToolResult::error(format!("task {action} needs an id"));
                };
                match action {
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
    out
}
