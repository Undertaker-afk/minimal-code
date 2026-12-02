//! Asynchronous approval of local developer commands (PLAN.md §22.1.2).
//!
//! When a host opts in ([`HostConfig::approve_commands`](crate::HostConfig::approve_commands)) the `run` tool no
//! longer decides from a fixed list alone. A command that is not on the exact `run_commands` allowlist becomes a
//! pending approval: the session emits [`SessionEvent::ApprovalRequested`] naming the run, the tool call, the exact
//! command and its working directory, and the tool waits until [`Session::respond_approval`] answers it.
//!
//! Safety properties, all covered by offline tests:
//!
//! * Nothing runs without an explicit [`ApprovalReply::Allow`] for that very request, or an exact allowlist hit.
//! * An edited command runs exactly the edited text. The model hears about the edit in one short system note.
//! * [`Remember::Session`] auto-allows that exact command for the rest of the session. [`Remember::Project`]
//!   writes it to the user settings document (never `.mc/config.toml`).
//! * Cancellation, run end, shutdown and drop deny every pending request and emit
//!   [`SessionEvent::ApprovalResolved`] with [`ApprovalOutcome::Cancelled`].
//! * A request is answered at most once; a repeated reply is [`ApprovalError::AlreadyAnswered`] and a reply that is
//!   late, names the wrong run or arrives after a cancel is [`ApprovalError::Stale`]. A blank edit or a failed
//!   project save leaves the request pending.
//! * Plan mode still refuses `run` at dispatch, so it never reaches this module, and allowlisted commands keep
//!   running without a prompt.
//!
//! A **network approval** (sandboxed mode, PLAN.md §19.3) shares the same events, ids and states: the sandbox policy
//! asks, the session emits [`SessionEvent::ApprovalRequested`] with [`ApprovalRequest::kind`] set to
//! [`ApprovalKind::Network`], and the connection waits for [`Session::respond_approval`] with a [`NetworkAnswer`]
//! (allow once, always allow, deny, always deny). Unanswered requests are denied when the run is cancelled or ends,
//! and by the sandbox policy's own timeout (default 120 s), which reports [`ApprovalOutcome::Cancelled`].

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use async_trait::async_trait;
use mc_agent::ToolCtx;
use mc_sandbox::{NetworkAnswer, NetworkAsk, NetworkAsker};
use mc_tools::{RunApproval, RunResolution};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use crate::host::{ProjectCommandStore, ProjectStoreError};
use crate::session::{RunId, RunTracker, SessionEvent};
use crate::snapshot::PendingPrompt;

/// How long an allowed command stays allowed (PLAN.md §12.6, §19).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Remember {
    /// This request only.
    #[default]
    Once,
    /// The exact executed command is auto-allowed for the rest of this session.
    Session,
    /// The exact executed command is written to the user project allowlist.
    Project,
}

/// The user's answer to one [`ApprovalRequest`].
///
/// [`ApprovalDecision`] converts into the old once-only allow or deny.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalReply {
    /// Run a command. `command: None` runs the requested text. `Some` runs that text instead.
    Allow {
        /// Replacement command line. Empty or whitespace is rejected and nothing runs.
        command: Option<String>,
        /// Whether to auto-allow the executed command later.
        remember: Remember,
    },
    /// Refuse it. Any draft edit is ignored.
    Deny,
    /// The answer to a [`ApprovalKind::Network`] request. Answering a command with it is
    /// [`ApprovalError::WrongKind`].
    Network(NetworkAnswer),
}

impl ApprovalReply {
    /// Allow the requested command once.
    pub fn allow() -> Self {
        Self::Allow {
            command: None,
            remember: Remember::Once,
        }
    }

    /// Refuse the request.
    pub fn deny() -> Self {
        Self::Deny
    }
}

impl From<NetworkAnswer> for ApprovalReply {
    fn from(answer: NetworkAnswer) -> Self {
        Self::Network(answer)
    }
}

impl From<ApprovalDecision> for ApprovalReply {
    fn from(decision: ApprovalDecision) -> Self {
        match decision {
            ApprovalDecision::Allow => Self::allow(),
            ApprovalDecision::Deny => Self::deny(),
        }
    }
}

/// One-line note for the model when the user changed the command.
///
/// Long commands are shortened. The note never includes the original text, so it is not a diff.
pub fn edited_command_note(executed: &str) -> String {
    const LIMIT: usize = 80;
    let count = executed.chars().count();
    let shown = if count <= LIMIT {
        executed.to_owned()
    } else {
        let head: String = executed.chars().take(48).collect();
        format!("{head}… ({count} chars)")
    };
    format!("The user edited the command before it ran. Executed: {shown}")
}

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

/// What an [`ApprovalRequest`] asks about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ApprovalKind {
    /// Run the command in `command`.
    #[default]
    Command,
    /// A sandboxed command (`command`) wants to connect to an unlisted host. Answer with a [`NetworkAnswer`].
    Network(NetworkTarget),
}

/// The destination of a [`ApprovalKind::Network`] request. HTTPS gives the host and port, never a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkTarget {
    /// Host name or IP literal, lowercase.
    pub host: String,
    /// Destination port.
    pub port: u16,
}

/// A command waiting for the user. Display `command` and `cwd` verbatim.
///
/// For [`ApprovalKind::Network`], `command` is the sandboxed command that opened the connection, `reason` reads
/// `network access to host:port`, and `cwd` is the workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalRequest {
    /// Command approval or network approval.
    pub kind: ApprovalKind,
    pub id: ApprovalId,
    /// The run that issued the command.
    pub run: RunId,
    /// The model's tool-call id, so a UI can attach the request to its tool row.
    pub call_id: String,
    /// The exact command string the `run` tool will execute.
    pub command: String,
    /// Short explanation supplied by the model.
    pub reason: Option<String>,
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
    /// The edited command was empty. The request is still pending.
    EmptyCommand,
    /// A network answer was given to a command request, or an edited command to a network request.
    WrongKind,
    /// `Remember::Project` was asked, but this session has no user settings to write.
    NotPersisted,
    /// The user settings document changed. Nothing was written and the request is still pending.
    RevisionConflict {
        /// Revision this session tried to replace.
        expected: u64,
        /// Revision found on disk.
        actual: u64,
    },
    /// The project allowlist could not be saved. The request is still pending.
    Persist,
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("no such approval request"),
            Self::Stale => f.write_str("the approval request is no longer pending"),
            Self::AlreadyAnswered => f.write_str("the approval request was already answered"),
            Self::EmptyCommand => f.write_str("the edited command is empty"),
            Self::WrongKind => f.write_str("the reply does not fit this kind of approval request"),
            Self::NotPersisted => f.write_str("this session has no project allowlist to update"),
            Self::RevisionConflict { expected, actual } => {
                write!(f, "stale settings revision: expected {expected}, found {actual}")
            }
            Self::Persist => f.write_str("the project allowlist could not be saved"),
        }
    }
}

impl std::error::Error for ApprovalError {}

#[derive(Clone, Copy)]
enum Settled {
    Answered,
    Cancelled,
}

/// How a pending request is answered.
enum Responder {
    Command(oneshot::Sender<RunResolution>),
    Network(oneshot::Sender<NetworkAnswer>),
}

struct Pending {
    run: RunId,
    call_id: String,
    cwd: PathBuf,
    command: String,
    reason: Option<String>,
    target: Option<NetworkTarget>,
    reply: Responder,
}

/// An approval restored from a snapshot. No tool waits on it; the session continues in a new run.
struct Restored {
    run: RunId,
    call_id: String,
    cwd: PathBuf,
    command: String,
    reason: Option<String>,
    state: RestoredState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RestoredState {
    Open,
    Answered,
    Cancelled,
}

/// The user's answer to a restored approval.
pub(crate) struct RestoredReply {
    pub(crate) run: RunId,
    /// The command the model asked to run.
    pub(crate) requested: String,
    pub(crate) resolution: RunResolution,
}

#[derive(Default)]
struct Inner {
    restored: HashMap<ApprovalId, Restored>,
    /// Commands allowed once by an answer to a restored approval; the next matching `run` consumes the entry.
    once: Vec<String>,
    next: ApprovalId,
    /// The run whose tools may ask; `None` while idle or closed.
    run: Option<RunId>,
    closed: bool,
    pending: HashMap<ApprovalId, Pending>,
    settled: HashMap<ApprovalId, Settled>,
    /// Exact commands that skip a prompt: the host allowlist plus commands remembered this session.
    auto: Vec<String>,
    /// Commands remembered during this session. [`Session::session_allowlist`](crate::Session::session_allowlist)
    /// returns this list.
    session: Vec<String>,
}

struct Prepared {
    resolution: RunResolution,
    remember: bool,
}

/// Pending-approval registry shared by the session facade and the `run` tool's approver.
pub(crate) struct Approvals {
    events: UnboundedSender<SessionEvent>,
    /// Told how many requests of a run are pending, so the run shows as awaiting approval.
    tracker: Arc<RunTracker>,
    grants: Option<Arc<dyn ProjectCommandStore>>,
    inner: Mutex<Inner>,
}

impl Approvals {
    pub(crate) fn new(
        events: UnboundedSender<SessionEvent>,
        allowed: Vec<String>,
        tracker: Arc<RunTracker>,
        grants: Option<Arc<dyn ProjectCommandStore>>,
    ) -> Self {
        let inner = Inner {
            auto: allowed,
            ..Default::default()
        };
        Self {
            events,
            tracker,
            grants,
            inner: Mutex::new(inner),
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

    fn settle(&self, inner: &Inner, id: ApprovalId, run: RunId, outcome: ApprovalOutcome) {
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
                self.settle(inner, id, pending.run, ApprovalOutcome::Cancelled);
            }
        }
    }

    /// Exact commands remembered during this session, in insertion order.
    pub(crate) fn session_allowlist(&self) -> Vec<String> {
        self.lock().session.clone()
    }

    /// Drop one session allowlist entry. `false` when it was not remembered this session.
    ///
    /// This does not rewrite the project allowlist. A command loaded from settings at open stays allowed
    /// until [`forget_project_command`](Self::forget_project_command) removes it.
    pub(crate) fn remove_session_allowance(&self, command: &str) -> bool {
        let mut inner = self.lock();
        let before = inner.session.len();
        inner.session.retain(|existing| existing != command);
        let removed = inner.session.len() != before;
        if removed {
            inner.auto.retain(|existing| existing != command);
        }
        removed
    }

    /// Remove `command` from the persisted project allowlist and from this session's auto-allow set.
    pub(crate) fn forget_project_command(&self, command: &str) -> Result<bool, ApprovalError> {
        let grants = self.grants.as_ref().ok_or(ApprovalError::NotPersisted)?;
        let removed = grants.forget(command).map_err(store_error)?;
        let mut inner = self.lock();
        let before = inner.auto.len();
        inner.session.retain(|existing| existing != command);
        inner.auto.retain(|existing| existing != command);
        Ok(removed || inner.auto.len() != before)
    }

    /// Re-shows an approval that was open when the snapshot was taken and announces it again.
    pub(crate) fn restore(
        &self,
        run: RunId,
        id: ApprovalId,
        call_id: String,
        command: String,
        cwd: PathBuf,
        reason: Option<String>,
    ) {
        let mut inner = self.lock();
        inner.next = inner.next.max(id);
        self.emit(SessionEvent::ApprovalRequested(ApprovalRequest {
            kind: ApprovalKind::Command,
            id,
            run,
            call_id: call_id.clone(),
            command: command.clone(),
            reason: reason.clone(),
            cwd: cwd.clone(),
        }));
        inner.restored.insert(
            id,
            Restored {
                run,
                call_id,
                cwd,
                command,
                reason,
                state: RestoredState::Open,
            },
        );
    }

    /// Open approvals, live and restored, for the snapshot.
    pub(crate) fn pending_prompts(&self) -> Vec<PendingPrompt> {
        let inner = self.lock();
        let mut found: Vec<(ApprovalId, PendingPrompt)> = inner
            .pending
            .iter()
            // A connection cannot outlive a restart, so a network question is not snapshotted.
            .filter(|(_, p)| p.target.is_none())
            .map(|(id, p)| {
                (
                    *id,
                    PendingPrompt::Approval {
                        run: p.run,
                        id: *id,
                        call_id: p.call_id.clone(),
                        command: p.command.clone(),
                        reason: p.reason.clone(),
                        cwd: p.cwd.clone(),
                    },
                )
            })
            .chain(
                inner
                    .restored
                    .iter()
                    .filter(|(_, r)| r.state == RestoredState::Open)
                    .map(|(id, r)| {
                        (
                            *id,
                            PendingPrompt::Approval {
                                run: r.run,
                                id: *id,
                                call_id: r.call_id.clone(),
                                command: r.command.clone(),
                                reason: r.reason.clone(),
                                cwd: r.cwd.clone(),
                            },
                        )
                    }),
            )
            .collect();
        found.sort_by_key(|(id, _)| *id);
        found.into_iter().map(|(_, prompt)| prompt).collect()
    }

    /// Answers a restored approval. `Ok(None)` when `id` is not a restored one (use [`respond`](Self::respond)).
    /// An allow is remembered as asked, or granted once for the next identical `run` command.
    pub(crate) fn respond_restored(
        &self,
        run: RunId,
        id: ApprovalId,
        reply: ApprovalReply,
    ) -> Result<Option<RestoredReply>, ApprovalError> {
        let requested = {
            let inner = self.lock();
            let Some(restored) = inner.restored.get(&id) else {
                return Ok(None);
            };
            match restored.state {
                RestoredState::Answered => return Err(ApprovalError::AlreadyAnswered),
                RestoredState::Cancelled => return Err(ApprovalError::Stale),
                RestoredState::Open if restored.run != run => return Err(ApprovalError::Stale),
                RestoredState::Open => restored.command.clone(),
            }
        };
        let prepared = self.prepare(&requested, reply)?;
        let mut inner = self.lock();
        let Some(restored) = inner.restored.get_mut(&id) else {
            return Err(ApprovalError::Stale);
        };
        if restored.state != RestoredState::Open {
            return Err(ApprovalError::Stale);
        }
        restored.state = RestoredState::Answered;
        let outcome = match &prepared.resolution {
            RunResolution::Allow { command, .. } => {
                if prepared.remember {
                    remember_exact(&mut inner.session, command);
                    remember_exact(&mut inner.auto, command);
                } else {
                    inner.once.push(command.clone());
                }
                ApprovalOutcome::Allowed
            }
            RunResolution::Deny => ApprovalOutcome::Denied,
        };
        self.emit(SessionEvent::ApprovalResolved { run, id, outcome });
        Ok(Some(RestoredReply {
            run,
            requested,
            resolution: prepared.resolution,
        }))
    }

    /// Cancels every still-open restored approval; returns the runs they belonged to.
    pub(crate) fn cancel_restored(&self) -> Vec<RunId> {
        let mut inner = self.lock();
        let mut ids: Vec<ApprovalId> = inner
            .restored
            .iter()
            .filter(|(_, r)| r.state == RestoredState::Open)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        let mut runs = Vec::new();
        for id in ids {
            if let Some(r) = inner.restored.get_mut(&id) {
                r.state = RestoredState::Cancelled;
                runs.push(r.run);
                self.emit(SessionEvent::ApprovalResolved {
                    run: r.run,
                    id,
                    outcome: ApprovalOutcome::Cancelled,
                });
            }
        }
        runs
    }

    /// Applies the user's answer. The first valid reply wins.
    ///
    /// A blank edit, a missing project store, or a failed settings write leaves the request pending.
    /// `Remember::Project` writes the user settings file before the reply is accepted.
    pub(crate) fn respond(&self, run: RunId, id: ApprovalId, reply: ApprovalReply) -> Result<(), ApprovalError> {
        let requested = {
            let inner = self.lock();
            classify(&inner, run, id)?;
            let pending = inner.pending.get(&id).ok_or(ApprovalError::Stale)?;
            if pending.target.is_some() {
                drop(inner);
                return self.respond_network(run, id, reply);
            }
            pending.command.clone()
        };
        if matches!(reply, ApprovalReply::Network(_)) {
            return Err(ApprovalError::WrongKind);
        }
        let prepared = match self.prepare(&requested, reply) {
            Ok(prepared) => prepared,
            Err(error) => {
                let inner = self.lock();
                classify(&inner, run, id)?;
                return Err(error);
            }
        };
        let mut inner = self.lock();
        classify(&inner, run, id)?;
        let Some(pending) = inner.pending.remove(&id) else {
            return Err(ApprovalError::Stale);
        };
        let Responder::Command(responder) = pending.reply else {
            return Err(ApprovalError::WrongKind);
        };
        if responder.send(prepared.resolution.clone()).is_err() {
            // The tool future is already gone (cancelled); nobody will act on the answer.
            inner.settled.insert(id, Settled::Cancelled);
            self.settle(&inner, id, pending.run, ApprovalOutcome::Cancelled);
            return Err(ApprovalError::Stale);
        }
        if prepared.remember
            && let RunResolution::Allow { command, .. } = &prepared.resolution
        {
            remember_exact(&mut inner.session, command);
            remember_exact(&mut inner.auto, command);
        }
        inner.settled.insert(id, Settled::Answered);
        let outcome = match prepared.resolution {
            RunResolution::Allow { .. } => ApprovalOutcome::Allowed,
            RunResolution::Deny => ApprovalOutcome::Denied,
        };
        self.settle(&inner, id, pending.run, outcome);
        Ok(())
    }

    /// Answers a pending network request. A command-style reply maps onto the closest network answer so a front-end
    /// that only knows allow and deny keeps working: allow is "allow once", `Remember::Project` is "always allow",
    /// deny is "deny once". An edited command is [`ApprovalError::WrongKind`].
    fn respond_network(&self, run: RunId, id: ApprovalId, reply: ApprovalReply) -> Result<(), ApprovalError> {
        let answer = match reply {
            ApprovalReply::Network(answer) => answer,
            ApprovalReply::Deny => NetworkAnswer::DenyOnce,
            ApprovalReply::Allow { command: Some(_), .. } => return Err(ApprovalError::WrongKind),
            ApprovalReply::Allow {
                remember: Remember::Project,
                ..
            } => NetworkAnswer::AllowAlways,
            ApprovalReply::Allow { .. } => NetworkAnswer::AllowOnce,
        };
        let mut inner = self.lock();
        classify(&inner, run, id)?;
        let Some(pending) = inner.pending.remove(&id) else {
            return Err(ApprovalError::Stale);
        };
        let Responder::Network(responder) = pending.reply else {
            return Err(ApprovalError::WrongKind);
        };
        if responder.send(answer).is_err() {
            // The connection already gave up (timeout or cancel); nobody will act on the answer.
            inner.settled.insert(id, Settled::Cancelled);
            self.settle(&inner, id, pending.run, ApprovalOutcome::Cancelled);
            return Err(ApprovalError::Stale);
        }
        inner.settled.insert(id, Settled::Answered);
        let outcome = if answer.allows() {
            ApprovalOutcome::Allowed
        } else {
            ApprovalOutcome::Denied
        };
        self.settle(&inner, id, pending.run, outcome);
        Ok(())
    }

    /// Validate the reply and, for [`Remember::Project`], persist it. Does not settle the request.
    fn prepare(&self, requested: &str, reply: ApprovalReply) -> Result<Prepared, ApprovalError> {
        match reply {
            ApprovalReply::Deny => Ok(Prepared {
                resolution: RunResolution::Deny,
                remember: false,
            }),
            ApprovalReply::Network(_) => Err(ApprovalError::WrongKind),
            ApprovalReply::Allow { command, remember } => {
                let executed = match command {
                    Some(edited) if edited.trim().is_empty() => return Err(ApprovalError::EmptyCommand),
                    Some(edited) => edited,
                    None => requested.to_owned(),
                };
                let note = (executed != requested).then(|| edited_command_note(&executed));
                if remember == Remember::Project {
                    let grants = self.grants.as_ref().ok_or(ApprovalError::NotPersisted)?;
                    grants.remember(&executed).map_err(store_error)?;
                }
                Ok(Prepared {
                    resolution: RunResolution::Allow {
                        command: executed,
                        note,
                    },
                    remember: remember != Remember::Once,
                })
            }
        }
    }

    /// Drops a request whose tool future ended without an answer (cancel drops the future).
    fn abandon(&self, id: ApprovalId) {
        let mut inner = self.lock();
        if let Some(pending) = inner.pending.remove(&id) {
            inner.settled.insert(id, Settled::Cancelled);
            self.settle(&inner, id, pending.run, ApprovalOutcome::Cancelled);
        }
    }

    fn is_allowlisted(&self, command: &str) -> bool {
        let mut inner = self.lock();
        if let Some(at) = inner.once.iter().position(|allowed| allowed == command) {
            inner.once.remove(at);
            return true;
        }
        inner.auto.iter().any(|allowed| allowed == command)
    }

    /// Registers the request and announces it. `None` when the session is closed, idle or unobserved.
    fn open_request(
        &self,
        call_id: &str,
        command: &str,
        cwd: &Path,
        reason: Option<&str>,
    ) -> Option<(ApprovalId, oneshot::Receiver<RunResolution>)> {
        let mut inner = self.lock();
        let run = inner.run.filter(|_| !inner.closed)?;
        inner.next += 1;
        let id = inner.next;
        let (reply, answer) = oneshot::channel();
        let request = ApprovalRequest {
            kind: ApprovalKind::Command,
            id,
            run,
            call_id: call_id.to_owned(),
            command: command.to_owned(),
            reason: reason.map(str::to_owned),
            cwd: cwd.to_path_buf(),
        };
        // Nobody can answer if the event stream is gone; deny instead of waiting forever.
        self.events.send(SessionEvent::ApprovalRequested(request)).ok()?;
        inner.pending.insert(
            id,
            Pending {
                run,
                call_id: call_id.to_owned(),
                cwd: cwd.to_path_buf(),
                command: command.to_owned(),
                reason: reason.map(str::to_owned),
                target: None,
                reply: Responder::Command(reply),
            },
        );
        self.pending_changed(&inner, run);
        Some((id, answer))
    }

    /// Registers a network request for the current run and announces it. `None` when the session is closed or
    /// idle (no run to attach it to), or unobserved.
    fn open_network_request(
        &self,
        ask: &NetworkAsk,
        cwd: &Path,
    ) -> Option<(ApprovalId, oneshot::Receiver<NetworkAnswer>)> {
        let mut inner = self.lock();
        let run = inner.run.filter(|_| !inner.closed)?;
        inner.next += 1;
        let id = inner.next;
        let (reply, answer) = oneshot::channel();
        let target = NetworkTarget {
            host: ask.host.clone(),
            port: ask.port,
        };
        let reason = format!("network access to {}:{}", ask.host, ask.port);
        let call_id = ask.call_id.clone().unwrap_or_default();
        let request = ApprovalRequest {
            kind: ApprovalKind::Network(target.clone()),
            id,
            run,
            call_id: call_id.clone(),
            command: ask.command.clone(),
            reason: Some(reason.clone()),
            cwd: cwd.to_path_buf(),
        };
        self.events.send(SessionEvent::ApprovalRequested(request)).ok()?;
        inner.pending.insert(
            id,
            Pending {
                run,
                call_id,
                cwd: cwd.to_path_buf(),
                command: ask.command.clone(),
                reason: Some(reason),
                target: Some(target),
                reply: Responder::Network(reply),
            },
        );
        self.pending_changed(&inner, run);
        Some((id, answer))
    }
}

/// The sandbox policy's way to ask the user: raises an [`ApprovalKind::Network`] request on the session.
pub(crate) struct NetworkApprover {
    approvals: Arc<Approvals>,
    cwd: PathBuf,
}

impl NetworkApprover {
    pub(crate) fn new(approvals: Arc<Approvals>, cwd: PathBuf) -> Self {
        Self { approvals, cwd }
    }
}

#[async_trait]
impl NetworkAsker for NetworkApprover {
    async fn ask(&self, ask: NetworkAsk) -> Option<NetworkAnswer> {
        let (id, answer) = self.approvals.open_network_request(&ask, &self.cwd)?;
        // Withdraws the request if this future is dropped (the policy's timeout, or the tool call ending).
        let _guard = PendingGuard {
            approvals: &self.approvals,
            id,
        };
        answer.await.ok()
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
        matches!(
            self.resolve_with_reason(command, cwd, call, None).await,
            RunResolution::Allow { .. }
        )
    }

    async fn resolve(&self, command: &str, cwd: &Path, call: &ToolCtx) -> RunResolution {
        self.resolve_with_reason(command, cwd, call, None).await
    }

    fn run_scope(&self) -> Option<u64> {
        self.lock().run
    }

    async fn resolve_with_reason(&self, command: &str, cwd: &Path, call: &ToolCtx, why: Option<&str>) -> RunResolution {
        if self.is_allowlisted(command) {
            return RunResolution::Allow {
                command: command.to_owned(),
                note: None,
            };
        }
        let Some((id, answer)) = self.open_request(&call.call_id, command, cwd, why) else {
            return RunResolution::Deny;
        };
        let _guard = PendingGuard { approvals: self, id };
        tokio::select! {
            biased;
            () = call.cancel.cancelled() => RunResolution::Deny,
            answer = answer => answer.unwrap_or(RunResolution::Deny),
        }
    }
}

fn classify(inner: &Inner, run: RunId, id: ApprovalId) -> Result<(), ApprovalError> {
    if id == 0 || id > inner.next {
        return Err(ApprovalError::Unknown);
    }
    match inner.pending.get(&id) {
        Some(pending) if pending.run != run => Err(ApprovalError::Stale),
        Some(_) => Ok(()),
        None => Err(match inner.settled.get(&id) {
            Some(Settled::Answered) => ApprovalError::AlreadyAnswered,
            _ => ApprovalError::Stale,
        }),
    }
}

fn remember_exact(list: &mut Vec<String>, command: &str) {
    if !list.iter().any(|existing| existing == command) {
        list.push(command.to_owned());
    }
}

fn store_error(error: ProjectStoreError) -> ApprovalError {
    match error {
        ProjectStoreError::RevisionConflict { expected, actual } => {
            ApprovalError::RevisionConflict { expected, actual }
        }
        ProjectStoreError::Failed => ApprovalError::Persist,
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use mc_sandbox::{NetworkAnswer, NetworkAsk, NetworkAsker, NetworkPolicyEngine, NetworkRules, PolicyOptions};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::{
        ApprovalError, ApprovalKind, ApprovalOutcome, ApprovalReply, Approvals, NetworkApprover, NetworkTarget,
        Remember, edited_command_note,
    };
    use crate::session::{RunTracker, SessionEvent};

    fn harness() -> (Arc<Approvals>, UnboundedReceiver<SessionEvent>) {
        let (events, rx) = unbounded_channel();
        let tracker = Arc::new(RunTracker::new(events.clone()));
        (Arc::new(Approvals::new(events, Vec::new(), tracker, None)), rx)
    }

    fn ask(host: &str) -> NetworkAsk {
        NetworkAsk {
            host: host.into(),
            port: 443,
            command: "curl https://example.test".into(),
            call_id: Some("call-3".into()),
            scope: Some(1),
        }
    }

    async fn next_request(rx: &mut UnboundedReceiver<SessionEvent>) -> super::ApprovalRequest {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("an event")
            {
                Some(SessionEvent::ApprovalRequested(request)) => return request,
                Some(_) => {}
                None => panic!("event stream closed"),
            }
        }
    }

    async fn next_resolved(rx: &mut UnboundedReceiver<SessionEvent>) -> ApprovalOutcome {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("an event")
            {
                Some(SessionEvent::ApprovalResolved { outcome, .. }) => return outcome,
                Some(_) => {}
                None => panic!("event stream closed"),
            }
        }
    }

    #[tokio::test]
    async fn a_network_question_is_a_network_kind_request_and_always_allow_answers_it() {
        let (approvals, mut rx) = harness();
        approvals.begin_run(4);
        let approver = Arc::new(NetworkApprover::new(Arc::clone(&approvals), "/work".into()));
        let waiting = tokio::spawn({
            let approver = Arc::clone(&approver);
            async move { approver.ask(ask("files.example.test")).await }
        });

        let request = next_request(&mut rx).await;
        assert_eq!(
            request.kind,
            ApprovalKind::Network(NetworkTarget {
                host: "files.example.test".into(),
                port: 443
            })
        );
        assert_eq!((request.run, request.call_id.as_str()), (4, "call-3"));
        assert_eq!(
            request.command, "curl https://example.test",
            "the command that opened the connection"
        );
        assert_eq!(
            request.reason.as_deref(),
            Some("network access to files.example.test:443")
        );
        assert_eq!(request.cwd, std::path::PathBuf::from("/work"));

        approvals
            .respond(4, request.id, NetworkAnswer::AllowAlways.into())
            .unwrap();
        assert_eq!(waiting.await.unwrap(), Some(NetworkAnswer::AllowAlways));
        assert_eq!(next_resolved(&mut rx).await, ApprovalOutcome::Allowed);
        assert_eq!(
            approvals.respond(4, request.id, NetworkAnswer::AllowOnce.into()),
            Err(ApprovalError::AlreadyAnswered)
        );
    }

    #[tokio::test]
    async fn a_command_style_reply_maps_to_the_closest_network_answer() {
        for (reply, expected) in [
            (ApprovalReply::deny(), NetworkAnswer::DenyOnce),
            (ApprovalReply::allow(), NetworkAnswer::AllowOnce),
            (
                ApprovalReply::Allow {
                    command: None,
                    remember: Remember::Project,
                },
                NetworkAnswer::AllowAlways,
            ),
            (NetworkAnswer::DenyAlways.into(), NetworkAnswer::DenyAlways),
        ] {
            let (approvals, mut rx) = harness();
            approvals.begin_run(1);
            let approver = Arc::new(NetworkApprover::new(Arc::clone(&approvals), ".".into()));
            let waiting = tokio::spawn({
                let approver = Arc::clone(&approver);
                async move { approver.ask(ask("h.example.test")).await }
            });
            let request = next_request(&mut rx).await;
            approvals.respond(1, request.id, reply).unwrap();
            assert_eq!(waiting.await.unwrap(), Some(expected));
        }
    }

    #[tokio::test]
    async fn an_edited_command_is_the_wrong_kind_for_a_network_request_and_leaves_it_pending() {
        let (approvals, mut rx) = harness();
        approvals.begin_run(1);
        let approver = Arc::new(NetworkApprover::new(Arc::clone(&approvals), ".".into()));
        let waiting = tokio::spawn({
            let approver = Arc::clone(&approver);
            async move { approver.ask(ask("h.example.test")).await }
        });
        let request = next_request(&mut rx).await;
        let edited = ApprovalReply::Allow {
            command: Some("curl evil".into()),
            remember: Remember::Once,
        };
        assert_eq!(approvals.respond(1, request.id, edited), Err(ApprovalError::WrongKind));
        approvals.respond(1, request.id, ApprovalReply::deny()).unwrap();
        assert_eq!(waiting.await.unwrap(), Some(NetworkAnswer::DenyOnce));
    }

    #[tokio::test]
    async fn cancelling_the_run_denies_the_waiting_connection() {
        let (approvals, mut rx) = harness();
        approvals.begin_run(2);
        let approver = Arc::new(NetworkApprover::new(Arc::clone(&approvals), ".".into()));
        let waiting = tokio::spawn({
            let approver = Arc::clone(&approver);
            async move { approver.ask(ask("h.example.test")).await }
        });
        let request = next_request(&mut rx).await;
        approvals.cancel_run(2);
        assert_eq!(waiting.await.unwrap(), None, "no answer means deny");
        assert_eq!(next_resolved(&mut rx).await, ApprovalOutcome::Cancelled);
        assert_eq!(
            approvals.respond(2, request.id, ApprovalReply::allow()),
            Err(ApprovalError::Stale)
        );
    }

    #[tokio::test]
    async fn nothing_is_asked_when_no_run_is_active() {
        let (approvals, mut rx) = harness();
        let approver = NetworkApprover::new(Arc::clone(&approvals), ".".into());
        assert_eq!(approver.ask(ask("h.example.test")).await, None);
        assert!(rx.try_recv().is_err(), "no request event without a run");
    }

    #[tokio::test]
    async fn the_policy_timeout_withdraws_the_question_and_denies() {
        let (approvals, mut rx) = harness();
        approvals.begin_run(1);
        let approver: Arc<dyn NetworkAsker> = Arc::new(NetworkApprover::new(Arc::clone(&approvals), ".".into()));
        let engine = NetworkPolicyEngine::new(
            NetworkRules::default(),
            Some(approver),
            PolicyOptions {
                ask_timeout: Duration::from_millis(150),
                resolve: false,
                ..PolicyOptions::default()
            },
        );
        let decision = tokio::spawn(async move { engine.decide("slow.example.test", 443).await });
        let request = next_request(&mut rx).await;
        let decision = decision.await.unwrap();
        assert!(!decision.allow, "{decision:?}");
        assert_eq!(decision.reason, mc_sandbox::Reason::TimedOut);
        assert_eq!(
            next_resolved(&mut rx).await,
            ApprovalOutcome::Cancelled,
            "the UI sees it withdrawn"
        );
        assert_eq!(
            approvals.respond(1, request.id, NetworkAnswer::AllowAlways.into()),
            Err(ApprovalError::Stale),
            "a late answer changes nothing"
        );
    }

    #[tokio::test]
    async fn an_answer_through_the_policy_engine_persists_always_allow_and_always_deny() {
        let (approvals, mut rx) = harness();
        approvals.begin_run(1);
        let approver: Arc<dyn NetworkAsker> = Arc::new(NetworkApprover::new(Arc::clone(&approvals), ".".into()));
        let saved: Arc<std::sync::Mutex<Vec<mc_sandbox::RuleSnapshot>>> = Arc::default();
        let sink = Arc::clone(&saved);
        let engine = NetworkPolicyEngine::new(
            NetworkRules::default().with_persist(move |s| sink.lock().unwrap().push(s.clone())),
            Some(approver),
            PolicyOptions {
                resolve: false,
                ..PolicyOptions::default()
            },
        );
        for (host, answer) in [
            ("a.example.test", NetworkAnswer::AllowAlways),
            ("b.example.test", NetworkAnswer::DenyAlways),
        ] {
            let engine = Arc::clone(&engine);
            let host_owned = host.to_owned();
            let decision = tokio::spawn(async move { engine.decide(&host_owned, 443).await });
            let request = next_request(&mut rx).await;
            assert!(matches!(&request.kind, ApprovalKind::Network(target) if target.host == host));
            approvals.respond(1, request.id, answer.into()).unwrap();
            assert_eq!(decision.await.unwrap().allow, answer.allows());
        }
        let last = saved.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last.allow, ["a.example.test"]);
        assert_eq!(last.deny, ["b.example.test"]);
    }

    #[test]
    fn an_edit_note_is_one_line_and_does_not_quote_a_long_command() {
        let short = edited_command_note("cargo test");
        assert_eq!(short, "The user edited the command before it ran. Executed: cargo test");
        assert!(!short.contains('\n'));

        let long = "x".repeat(200);
        let note = edited_command_note(&long);
        assert!(!note.contains('\n'));
        assert!(!note.contains(&long));
        assert!(note.contains("200 chars"));
        assert!(!note.contains("diff"));
    }
}
