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

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
    time::Duration,
};

use mc_agent::{Agent, AgentEvent, AgentHandle};
use mc_changes::UncommittedChange;
use mc_tokens::Usage;
use tokio::{
    runtime::Handle,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender, error::TryRecvError},
    task::JoinHandle,
};

use mc_tools::RunApproval;

use crate::{
    approval::{ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalRequest, Approvals},
    host::{AgentHost, HostConfig},
};

/// Identifies one prompt; increases by one per accepted prompt, starting at 1.
pub type RunId = u64;

/// What the agent may do. Mirrors the CLI's `/plan` and `/build`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Full toolset.
    #[default]
    Build,
    /// Only `read` and `search`; everything else is refused at dispatch.
    Plan,
}

impl Mode {
    pub fn is_plan(self) -> bool {
        self == Self::Plan
    }
}

/// One item of the live stream.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    /// A prompt was accepted and its run is starting.
    RunStarted {
        run: RunId,
    },
    /// An event of run `run`. The last one of a run is [`AgentEvent::Finished`]; by the time you see it the session
    /// is idle again, so the next [`Session::prompt`] will be accepted.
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
    ModeChanged(Mode),
    ModelChanged {
        model: String,
    },
    /// The session was closed; no further events follow (except possibly the tail of an in-flight run when the
    /// session was dropped rather than [`Session::shutdown`]).
    Closed,
}

/// Why a facade call was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionError {
    /// A prompt is in flight; wait for [`AgentEvent::Finished`] or [`Session::cancel`] it.
    Busy,
    /// The session was shut down.
    Closed,
    /// Unknown model, missing credentials, budget without price, ...
    Model(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("a prompt is already running; wait for it to finish or cancel it"),
            Self::Closed => f.write_str("the session is closed"),
            Self::Model(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for SessionError {}

/// Point-in-time view for status bars. Totals are refreshed when a run ends.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub model: String,
    pub mode: Mode,
    /// The prompt currently in flight, if any.
    pub running: Option<RunId>,
    /// Requests issued in this session.
    pub turns: u32,
    pub usage: Usage,
    pub usd: f64,
    pub closed: bool,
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

struct State {
    /// `Some` while idle; moved into the run task while a prompt is in flight.
    agent: Option<Agent>,
    running: Option<RunId>,
    task: Option<JoinHandle<()>>,
    next_run: RunId,
    mode: Mode,
    model: String,
    turns: u32,
    usage: Usage,
    usd: f64,
    closed: bool,
}

struct Shared {
    host: Arc<AgentHost>,
    handle: AgentHandle,
    rt: Handle,
    events: UnboundedSender<SessionEvent>,
    approvals: Arc<Approvals>,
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
}

/// A live agent session on one workspace: one prompt in flight, cancel, mode and model controls.
///
/// Dropping the session cancels any run and closes it; prefer [`Session::shutdown`] to also wait for the run to
/// unwind.
pub struct Session {
    shared: Arc<Shared>,
}

impl Session {
    /// Opens a workspace: loads instructions, builds the provider and tools and the agent, all on the runtime's
    /// blocking pool, so the caller's thread never blocks. Returns the session and its event stream.
    pub async fn open(config: HostConfig, rt: Handle) -> Result<(Self, SessionEvents), String> {
        let (events, rx, approvals, policy) = Self::channel(&config);
        let built = rt
            .spawn_blocking(move || {
                let host = AgentHost::new(config)?;
                let agent = host.build_agent_with(policy)?;
                Ok::<_, String>((host, agent))
            })
            .await
            .map_err(|e| format!("open workspace: {e}"))??;
        Ok(Self::from_parts(built.0, built.1, rt, events, rx, approvals))
    }

    /// Blocking variant of [`open`](Self::open) for hosts that open before their UI starts.
    pub fn open_blocking(config: HostConfig, rt: Handle) -> Result<(Self, SessionEvents), String> {
        let (events, rx, approvals, policy) = Self::channel(&config);
        let host = AgentHost::new(config)?;
        let agent = host.build_agent_with(policy)?;
        Ok(Self::from_parts(host, agent, rt, events, rx, approvals))
    }

    /// The event stream, the approval registry feeding it, and the `run` policy to build the agent with
    /// (`None` keeps the allowlist-only behaviour).
    #[allow(clippy::type_complexity)]
    fn channel(
        config: &HostConfig,
    ) -> (
        UnboundedSender<SessionEvent>,
        UnboundedReceiver<SessionEvent>,
        Arc<Approvals>,
        Option<Arc<dyn RunApproval>>,
    ) {
        let (events, rx) = mpsc::unbounded_channel();
        let approvals = Arc::new(Approvals::new(events.clone(), config.run_commands.clone()));
        let policy = config
            .approve_commands
            .then(|| Arc::clone(&approvals) as Arc<dyn RunApproval>);
        (events, rx, approvals, policy)
    }

    fn from_parts(
        host: AgentHost,
        agent: Agent,
        rt: Handle,
        events: UnboundedSender<SessionEvent>,
        rx: UnboundedReceiver<SessionEvent>,
        approvals: Arc<Approvals>,
    ) -> (Self, SessionEvents) {
        let state = State {
            model: agent.config().model.clone(),
            usage: agent.usage(),
            usd: agent.spent_usd(),
            turns: agent.turns(),
            agent: Some(agent),
            running: None,
            task: None,
            next_run: 0,
            mode: Mode::Build,
            closed: false,
        };
        let handle = state.agent.as_ref().map(Agent::handle).expect("agent just stored");
        let shared = Arc::new(Shared {
            host: Arc::new(host),
            handle,
            rt,
            events,
            approvals,
            state: Mutex::new(state),
        });
        (Self { shared }, SessionEvents { rx })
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
    /// Does not modify workspace files.
    pub fn rollback_uncommitted(&self, call_id: &str) -> Vec<UncommittedChange> {
        self.shared.host.rollback_uncommitted(call_id)
    }

    /// Drops one path from a call in the projection. Does not modify workspace files.
    pub fn rollback_uncommitted_path(&self, call_id: &str, relative_path: &str) -> Option<UncommittedChange> {
        self.shared.host.rollback_uncommitted_path(call_id, relative_path)
    }

    /// Every configured model id, sorted.
    pub fn models(&self) -> Vec<String> {
        self.shared.host.model_ids()
    }

    /// Current model, mode, run state and usage totals.
    pub fn info(&self) -> SessionInfo {
        let s = self.shared.lock();
        SessionInfo {
            model: s.model.clone(),
            mode: s.mode,
            running: s.running,
            turns: s.turns,
            usage: s.usage,
            usd: s.usd,
            closed: s.closed,
        }
    }

    /// Starts a prompt. Returns at once; follow it through the event stream. Refused with [`SessionError::Busy`]
    /// while another prompt is in flight. The text is sent as written (no `@file` expansion).
    pub fn prompt(&self, text: impl Into<String>) -> Result<RunId, SessionError> {
        let text = text.into();
        let mut s = self.shared.lock();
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
        self.shared.approvals.begin_run(run);
        self.shared.send(SessionEvent::RunStarted { run });
        // Spawned while the lock is held: the task cannot finish (it needs the lock) before its handle is stored.
        s.task = Some(
            self.shared
                .rt
                .spawn(run_task(Arc::clone(&self.shared), agent, text, run)),
        );
        Ok(run)
    }

    /// Interrupts the prompt in flight: the stream stops, running tools are dropped and the transcript stays
    /// valid. Returns `false` (and does nothing) when idle. The run still ends with `Finished(Interrupted)`.
    pub fn cancel(&self) -> bool {
        let Some(run) = self.shared.lock().running else {
            return false;
        };
        self.shared.cancel_run(run);
        self.shared.approvals.cancel_run(run);
        true
    }

    /// Answers the pending approval `approval` of `run` (from [`SessionEvent::ApprovalRequested`]). The first
    /// reply wins: a repeat is [`ApprovalError::AlreadyAnswered`]; one that is late, names another run or follows a
    /// cancel is [`ApprovalError::Stale`]. Rejected replies change nothing. Never blocks.
    pub fn respond_approval(
        &self,
        run: RunId,
        approval: ApprovalId,
        decision: ApprovalDecision,
    ) -> Result<(), ApprovalError> {
        self.shared.approvals.respond(run, approval, decision)
    }

    /// Switches between Build and Plan. Only while idle, like the CLI.
    pub fn set_mode(&self, mode: Mode) -> Result<(), SessionError> {
        let mut s = self.shared.lock();
        if s.closed {
            return Err(SessionError::Closed);
        }
        let agent = s.agent.as_mut().ok_or(SessionError::Busy)?;
        agent.set_plan_mode(mode.is_plan());
        if s.mode != mode {
            s.mode = mode;
            self.shared.send(SessionEvent::ModeChanged(mode));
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
        let agent = s.agent.as_mut().ok_or(SessionError::Busy)?;
        self.shared
            .host
            .apply_switch(agent, switch)
            .map_err(SessionError::Model)?;
        s.model = id.clone();
        self.shared.send(SessionEvent::ModelChanged { model: id });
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

    /// Cancels any run, waits for it to unwind, closes the session and emits [`SessionEvent::Closed`]. Idempotent.
    pub async fn shutdown(&self) {
        let (run, task) = {
            let mut s = self.shared.lock();
            if s.closed && s.task.is_none() {
                return;
            }
            s.closed = true;
            (s.running, s.task.take())
        };
        self.shared.approvals.close();
        if let Some(run) = run {
            self.shared.cancel_run(run);
        }
        if let Some(task) = task {
            let _ = task.await;
        }
        self.shared.send(SessionEvent::Closed);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let (run, was_closed) = {
            let mut s = self.shared.lock();
            let was_closed = s.closed;
            s.closed = true;
            (s.running, was_closed)
        };
        self.shared.approvals.close();
        if let Some(run) = run {
            self.shared.cancel_run(run);
        }
        if !was_closed {
            self.shared.send(SessionEvent::Closed);
        }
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
        {
            let mut s = self.shared.lock();
            s.running = None;
            s.closed = true;
        }
        self.shared.approvals.close();
        self.shared.send(SessionEvent::Agent {
            run: self.run,
            event: AgentEvent::Error {
                message: "the agent task ended unexpectedly; the session was closed".into(),
            },
        });
        self.shared.send(SessionEvent::Closed);
    }
}

async fn run_task(shared: Arc<Shared>, mut agent: Agent, text: String, run: RunId) {
    let mut guard = RunGuard {
        shared: Arc::clone(&shared),
        run,
        armed: true,
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
    let agent_ref = &mut agent;
    let execute = async move {
        let _summary = agent_ref.run(text, &tx).await;
        // `tx` drops here, which ends the forwarder below.
    };
    let forward = async {
        let mut finished = None;
        while let Some(event) = rx.recv().await {
            if matches!(event, AgentEvent::Finished(_)) {
                // Held back until the agent is stored again, so a front-end that reacts to it can prompt at once.
                finished = Some(event);
            } else {
                shared.send(SessionEvent::Agent { run, event });
            }
        }
        finished
    };
    let ((), finished) = tokio::join!(execute, forward);
    shared.approvals.end_run(run);
    {
        let mut s = shared.lock();
        s.turns = agent.turns();
        s.usage = agent.usage();
        s.usd = agent.spent_usd();
        s.running = None;
        s.task = None;
        if !s.closed {
            s.agent = Some(agent);
        }
    }
    guard.armed = false;
    if let Some(event) = finished {
        shared.send(SessionEvent::Agent { run, event });
    }
}
