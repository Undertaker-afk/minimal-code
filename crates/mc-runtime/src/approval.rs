//! Asynchronous approval of local developer commands (PLAN.md §22.1.2).
//!
//! When a host opts in ([`HostConfig::approve_commands`](crate::HostConfig::approve_commands)) the `run` tool no
//! longer decides from a fixed list alone. A command that is not on the exact `run_commands` allowlist becomes a
//! pending approval: the session emits [`SessionEvent::ApprovalRequested`] naming the run, the tool call, the exact
//! command and its working directory, and the tool waits until [`Session::respond_approval`] answers it.
//!
//! Safety properties, all covered by offline tests:
//!
//! * Nothing runs without an explicit [`ApprovalDecision::Allow`] for that very request.
//! * Cancellation, run end, shutdown and drop deny every pending request and emit
//!   [`SessionEvent::ApprovalResolved`] with [`ApprovalOutcome::Cancelled`].
//! * A request is answered at most once; a repeated reply is [`ApprovalError::AlreadyAnswered`] and a reply that is
//!   late, names the wrong run or arrives after a cancel is [`ApprovalError::Stale`]. Neither changes any state.
//! * Plan mode still refuses `run` at dispatch, so it never reaches this module, and allowlisted commands keep
//!   running without a prompt.

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use async_trait::async_trait;
use mc_agent::ToolCtx;
use mc_tools::RunApproval;
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use crate::session::{RunId, RunTracker, SessionEvent};

/// Identifies one approval request; unique within a session, starting at 1.
pub type ApprovalId = u64;

/// The user's answer to one [`ApprovalRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// Run exactly the requested command, once.
    Allow,
    /// Refuse it; the model sees a denial.
    Deny,
}

/// How a request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalOutcome {
    Allowed,
    Denied,
    /// Denied without an answer: the run was cancelled or ended, or the session shut down.
    Cancelled,
}

/// A command waiting for the user. Display `command` and `cwd` verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    /// The run that issued the command.
    pub run: RunId,
    /// The model's tool-call id, so a UI can attach the request to its tool row.
    pub call_id: String,
    /// The exact command string the `run` tool will execute.
    pub command: String,
    /// Directory it will run in (the workspace root).
    pub cwd: PathBuf,
}

/// Why [`Session::respond_approval`](crate::Session::respond_approval) refused a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalError {
    /// No such request was ever issued.
    Unknown,
    /// The request is no longer pending (cancelled, run over, session closed) or belongs to another run.
    Stale,
    /// The request was already answered; the first answer stands.
    AlreadyAnswered,
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "no such approval request",
            Self::Stale => "the approval request is no longer pending",
            Self::AlreadyAnswered => "the approval request was already answered",
        })
    }
}

impl std::error::Error for ApprovalError {}

#[derive(Clone, Copy)]
enum Settled {
    Answered,
    Cancelled,
}

struct Pending {
    run: RunId,
    reply: oneshot::Sender<bool>,
}

#[derive(Default)]
struct Inner {
    next: ApprovalId,
    /// The run whose tools may ask; `None` while idle or closed.
    run: Option<RunId>,
    closed: bool,
    pending: HashMap<ApprovalId, Pending>,
    settled: HashMap<ApprovalId, Settled>,
}

/// Pending-approval registry shared by the session facade and the `run` tool's approver.
pub(crate) struct Approvals {
    events: UnboundedSender<SessionEvent>,
    allowed: Vec<String>,
    /// Told how many requests of a run are pending, so the run shows as awaiting approval.
    tracker: Arc<RunTracker>,
    inner: Mutex<Inner>,
}

impl Approvals {
    pub(crate) fn new(events: UnboundedSender<SessionEvent>, allowed: Vec<String>, tracker: Arc<RunTracker>) -> Self {
        Self {
            events,
            allowed,
            tracker,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Reports `run`'s pending count to the run tracker (under the registry lock, so states follow the requests).
    fn pending_changed(&self, inner: &Inner, run: RunId) {
        let pending = inner.pending.values().filter(|p| p.run == run).count();
        self.tracker.approvals_pending(run, pending);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Events are sent while the lock is held so `Requested` / `Resolved` can never be reordered.
    fn emit(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }

    fn resolve(&self, inner: &Inner, id: ApprovalId, run: RunId, outcome: ApprovalOutcome) {
        self.emit(SessionEvent::ApprovalResolved { run, id, outcome });
        self.pending_changed(inner, run);
    }

    /// Tools of `run` may now ask.
    pub(crate) fn begin_run(&self, run: RunId) {
        self.lock().run = Some(run);
    }

    /// The run is over: nothing may be pending any more.
    pub(crate) fn end_run(&self, run: RunId) {
        let mut inner = self.lock();
        if inner.run == Some(run) {
            inner.run = None;
        }
        self.cancel_locked(&mut inner, Some(run));
    }

    /// Denies the pending requests of `run` right away (a cancel does not wait for the tool future to unwind).
    pub(crate) fn cancel_run(&self, run: RunId) {
        let mut inner = self.lock();
        self.cancel_locked(&mut inner, Some(run));
    }

    /// Session closed: deny everything and refuse new requests.
    pub(crate) fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.run = None;
        self.cancel_locked(&mut inner, None);
    }

    fn cancel_locked(&self, inner: &mut Inner, run: Option<RunId>) {
        let mut ids: Vec<ApprovalId> = inner
            .pending
            .iter()
            .filter(|(_, p)| run.is_none_or(|r| p.run == r))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            if let Some(pending) = inner.pending.remove(&id) {
                // Dropping the sender wakes the waiting tool with a denial.
                inner.settled.insert(id, Settled::Cancelled);
                self.resolve(inner, id, pending.run, ApprovalOutcome::Cancelled);
            }
        }
    }

    /// Applies the user's answer. The first valid reply wins; anything else is rejected without side effects.
    pub(crate) fn respond(&self, run: RunId, id: ApprovalId, decision: ApprovalDecision) -> Result<(), ApprovalError> {
        let mut inner = self.lock();
        if id == 0 || id > inner.next {
            return Err(ApprovalError::Unknown);
        }
        match inner.pending.get(&id) {
            Some(pending) if pending.run != run => return Err(ApprovalError::Stale),
            Some(_) => {}
            None => {
                return Err(match inner.settled.get(&id) {
                    Some(Settled::Answered) => ApprovalError::AlreadyAnswered,
                    _ => ApprovalError::Stale,
                });
            }
        }
        let Some(pending) = inner.pending.remove(&id) else {
            return Err(ApprovalError::Stale);
        };
        let allow = decision == ApprovalDecision::Allow;
        if pending.reply.send(allow).is_err() {
            // The tool future is already gone (cancelled); nobody will act on the answer.
            inner.settled.insert(id, Settled::Cancelled);
            self.resolve(&inner, id, pending.run, ApprovalOutcome::Cancelled);
            return Err(ApprovalError::Stale);
        }
        inner.settled.insert(id, Settled::Answered);
        let outcome = if allow {
            ApprovalOutcome::Allowed
        } else {
            ApprovalOutcome::Denied
        };
        self.resolve(&inner, id, pending.run, outcome);
        Ok(())
    }

    /// Drops a request whose tool future ended without an answer (cancel drops the future).
    fn abandon(&self, id: ApprovalId) {
        let mut inner = self.lock();
        if let Some(pending) = inner.pending.remove(&id) {
            inner.settled.insert(id, Settled::Cancelled);
            self.resolve(&inner, id, pending.run, ApprovalOutcome::Cancelled);
        }
    }

    fn is_allowlisted(&self, command: &str) -> bool {
        self.allowed.iter().any(|allowed| allowed == command)
    }

    /// Registers the request and announces it. `None` when the session is closed, idle or unobserved.
    fn open_request(&self, call_id: &str, command: &str, cwd: &Path) -> Option<(ApprovalId, oneshot::Receiver<bool>)> {
        let mut inner = self.lock();
        let run = inner.run.filter(|_| !inner.closed)?;
        inner.next += 1;
        let id = inner.next;
        let (reply, answer) = oneshot::channel();
        let request = ApprovalRequest {
            id,
            run,
            call_id: call_id.to_owned(),
            command: command.to_owned(),
            cwd: cwd.to_path_buf(),
        };
        // Nobody can answer if the event stream is gone; deny instead of waiting forever.
        self.events.send(SessionEvent::ApprovalRequested(request)).ok()?;
        inner.pending.insert(id, Pending { run, reply });
        self.pending_changed(&inner, run);
        Some((id, answer))
    }
}

/// Removes the request if the waiting tool future is dropped before an answer arrives.
struct PendingGuard<'a> {
    approvals: &'a Approvals,
    id: ApprovalId,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.approvals.abandon(self.id);
    }
}

#[async_trait]
impl RunApproval for Approvals {
    /// Synchronous callers can only use the allowlist; they can never prompt.
    fn approve(&self, command: &str, _cwd: &Path) -> bool {
        self.is_allowlisted(command)
    }

    async fn approve_call(&self, command: &str, cwd: &Path, call: &ToolCtx) -> bool {
        if self.is_allowlisted(command) {
            return true;
        }
        let Some((id, answer)) = self.open_request(&call.call_id, command, cwd) else {
            return false;
        };
        let _guard = PendingGuard { approvals: self, id };
        tokio::select! {
            biased;
            () = call.cancel.cancelled() => false,
            answer = answer => answer.unwrap_or(false),
        }
    }
}
