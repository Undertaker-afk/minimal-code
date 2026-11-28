//! The broker (host side) and task handles (worker side).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::error::{Error, Result};
use crate::types::*;

/// Millisecond clock. Injectable so deadlines are testable and replayable.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// Monotonic wall clock starting at 0 when created.
#[derive(Debug)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self { start: Instant::now() }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Manually advanced clock for tests and deterministic replay.
#[derive(Debug, Default)]
pub struct ManualClock(AtomicU64);

impl ManualClock {
    pub fn new(start_ms: u64) -> Self {
        Self(AtomicU64::new(start_ms))
    }

    pub fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

// ---- state ---------------------------------------------------------------------------------

#[derive(Default)]
struct Inbox {
    pending: VecDeque<Delivery>,
    inflight: Vec<Delivery>,
}

impl Inbox {
    fn request_count(&self) -> usize {
        let is_req = |d: &&Delivery| matches!(d.body, DeliveryBody::Request { .. });
        self.pending.iter().filter(is_req).count() + self.inflight.iter().filter(is_req).count()
    }
}

struct TaskEntry {
    active: bool,
    inbox: Inbox,
}

struct ReplyRecord {
    id: MessageId,
    from: TaskId,
    payload: ReplyPayload,
}

struct Thread {
    requester: TaskId,
    recipient: TaskId,
    request_key: ClientKey,
    payload: RequestPayload,
    blocking: bool,
    requested_deadline_ms: Option<u64>,
    created_at_ms: u64,
    deadline_at_ms: u64,
    status: RequestStatus,
    delivered: bool,
    replies: Vec<ReplyRecord>,
    reply_keys: HashMap<(TaskId, ClientKey), usize>,
}

struct State {
    cfg: Config,
    clock: Arc<dyn Clock>,
    next_id: u64,
    tasks: HashMap<TaskId, TaskEntry>,
    threads: BTreeMap<MessageId, Thread>,
    request_keys: HashMap<(TaskId, ClientKey), MessageId>,
    /// Requests each task is blocked on. An edge task -> thread.recipient exists per entry.
    waits: HashMap<TaskId, BTreeSet<MessageId>>,
    events: VecDeque<Event>,
    dropped_events: u64,
}

struct Shared {
    session: SessionId,
    state: Mutex<State>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Every mutation keeps the maps consistent between statements that can panic, so a
        // poisoned lock still guards usable data.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn alloc(&mut self) -> MessageId {
        self.next_id += 1;
        MessageId(self.next_id)
    }

    fn push_event(&mut self, e: Event) {
        if self.events.len() >= self.cfg.max_events {
            self.events.pop_front();
            self.dropped_events += 1;
        }
        self.events.push_back(e);
    }

    fn is_active(&self, t: &TaskId) -> bool {
        self.tasks.get(t).is_some_and(|e| e.active)
    }

    fn require_active(&self, t: &TaskId) -> Result<()> {
        if self.is_active(t) {
            Ok(())
        } else {
            Err(Error::HandleRevoked)
        }
    }

    fn push_delivery(&mut self, to: &TaskId, d: Delivery) {
        if let Some(e) = self.tasks.get_mut(to)
            && e.active
        {
            e.inbox.pending.push_back(d);
        }
    }

    fn notice(&mut self, to: &TaskId, request: MessageId, status: RequestStatus) {
        let id = self.alloc();
        let d = Delivery {
            id,
            from: Origin::Host,
            correlation: Some(request),
            body: DeliveryBody::Closed(status),
            attempt: 0,
        };
        self.push_delivery(to, d);
    }

    fn add_wait(&mut self, task: &TaskId, request: MessageId, on: &TaskId) {
        if self.waits.entry(task.clone()).or_default().insert(request) {
            self.push_event(Event::Blocked {
                task: task.clone(),
                request,
                on: on.clone(),
            });
        }
    }

    fn release_wait(&mut self, task: &TaskId, request: MessageId) {
        let Some(set) = self.waits.get_mut(task) else { return };
        if set.remove(&request) {
            if set.is_empty() {
                self.waits.remove(task);
            }
            self.push_event(Event::Unblocked {
                task: task.clone(),
                request,
            });
        }
    }

    /// Path `waiter -> target -> ... -> waiter` if adding the edge `waiter -> target` closes a cycle.
    fn would_cycle(&self, waiter: &TaskId, target: &TaskId) -> Option<Vec<TaskId>> {
        fn dfs<'a>(
            s: &'a State,
            node: &'a TaskId,
            goal: &TaskId,
            seen: &mut HashSet<&'a TaskId>,
            path: &mut Vec<&'a TaskId>,
        ) -> bool {
            path.push(node);
            if node == goal {
                return true;
            }
            if seen.insert(node)
                && let Some(reqs) = s.waits.get(node)
            {
                for r in reqs {
                    if let Some(t) = s.threads.get(r)
                        && dfs(s, &t.recipient, goal, seen, path)
                    {
                        return true;
                    }
                }
            }
            path.pop();
            false
        }
        let mut path = Vec::new();
        if dfs(self, target, waiter, &mut HashSet::new(), &mut path) {
            let mut out = vec![waiter.clone()];
            out.extend(path.into_iter().cloned());
            Some(out)
        } else {
            None
        }
    }

    fn make_room(&mut self) -> Result<()> {
        if self.threads.len() < self.cfg.max_threads {
            return Ok(());
        }
        let victim = self
            .threads
            .iter()
            .find(|(_, t)| t.status.is_terminal())
            .map(|(id, _)| *id);
        match victim {
            Some(id) => {
                if let Some(t) = self.threads.remove(&id) {
                    self.request_keys.remove(&(t.requester, t.request_key));
                }
                Ok(())
            }
            None => Err(Error::ThreadLimit {
                max: self.cfg.max_threads,
            }),
        }
    }

    /// Move an exchange to a terminal status caused by the host or the requester (no reply).
    fn close(&mut self, id: MessageId, status: RequestStatus, to_requester: bool, to_recipient: bool) {
        let Some(t) = self.threads.get_mut(&id) else { return };
        t.status = status;
        let (requester, recipient, delivered) = (t.requester.clone(), t.recipient.clone(), t.delivered);
        self.release_wait(&requester, id);
        if !delivered && let Some(e) = self.tasks.get_mut(&recipient) {
            e.inbox.pending.retain(|d| d.id != id);
        }
        if to_requester {
            self.notice(&requester, id, status);
        }
        if to_recipient && delivered {
            self.notice(&recipient, id, status);
        }
    }

    // ---- worker operations ------------------------------------------------------------

    fn request(&mut self, from: &TaskId, req: SendRequest) -> Result<Sent> {
        self.require_active(from)?;
        req.payload.validate(self.cfg.max_body_bytes)?;
        if let Some(id) = self.request_keys.get(&(from.clone(), req.key.clone())) {
            let t = &self.threads[id];
            let same = t.recipient == req.to
                && t.payload == req.payload
                && t.blocking == req.blocking
                && t.requested_deadline_ms == req.deadline_ms;
            return if same {
                Ok(Sent {
                    id: *id,
                    duplicate: true,
                })
            } else {
                Err(Error::IdempotencyConflict)
            };
        }
        if req.deadline_ms == Some(0) {
            return Err(Error::InvalidPayload("deadline must be non-zero".into()));
        }
        if req.to == *from {
            return Err(Error::SelfRequest);
        }
        match self.tasks.get(&req.to) {
            None => return Err(Error::UnknownRecipient(req.to)),
            Some(e) if !e.active => return Err(Error::RecipientUnavailable(req.to)),
            Some(e) if e.inbox.request_count() >= self.cfg.max_inbox_depth => {
                return Err(Error::InboxFull {
                    recipient: req.to,
                    max: self.cfg.max_inbox_depth,
                });
            }
            Some(_) => {}
        }
        let open = self
            .threads
            .values()
            .filter(|t| t.requester == *from && !t.status.is_terminal())
            .count();
        if open >= self.cfg.max_open_requests_per_sender {
            return Err(Error::TooManyOpenRequests {
                max: self.cfg.max_open_requests_per_sender,
            });
        }
        if req.blocking
            && let Some(path) = self.would_cycle(from, &req.to)
        {
            return Err(Error::DependencyCycle(path));
        }
        self.make_room()?;

        let now = self.clock.now_ms();
        let span = req
            .deadline_ms
            .unwrap_or(self.cfg.default_deadline_ms)
            .min(self.cfg.max_deadline_ms);
        let deadline_at_ms = now.saturating_add(span);
        let id = self.alloc();
        self.threads.insert(
            id,
            Thread {
                requester: from.clone(),
                recipient: req.to.clone(),
                request_key: req.key.clone(),
                payload: req.payload.clone(),
                blocking: req.blocking,
                requested_deadline_ms: req.deadline_ms,
                created_at_ms: now,
                deadline_at_ms,
                status: RequestStatus::Open,
                delivered: false,
                replies: Vec::new(),
                reply_keys: HashMap::new(),
            },
        );
        self.request_keys.insert((from.clone(), req.key), id);
        let d = Delivery {
            id,
            from: Origin::Task(from.clone()),
            correlation: None,
            body: DeliveryBody::Request {
                payload: req.payload,
                blocking: req.blocking,
                deadline_at_ms,
            },
            attempt: 0,
        };
        self.push_delivery(&req.to, d);
        if req.blocking {
            self.add_wait(from, id, &req.to);
        }
        Ok(Sent { id, duplicate: false })
    }

    fn reply(&mut self, from: &TaskId, key: ClientKey, request: MessageId, payload: ReplyPayload) -> Result<Sent> {
        self.require_active(from)?;
        let t = self.threads.get(&request).ok_or(Error::UnknownRequest(request))?;
        let role = if *from == t.recipient {
            Role::Recipient
        } else if *from == t.requester {
            Role::Requester
        } else {
            return Err(Error::NotParticipant(request));
        };
        if let Some(&i) = t.reply_keys.get(&(from.clone(), key.clone())) {
            let r = &t.replies[i];
            return if r.payload == payload {
                Ok(Sent {
                    id: r.id,
                    duplicate: true,
                })
            } else {
                Err(Error::IdempotencyConflict)
            };
        }
        payload.validate(&t.payload, self.cfg.max_body_bytes)?;
        let status = t.status;
        if status.is_terminal() {
            return Err(Error::RequestClosed { request, status });
        }
        if !t.delivered {
            return Err(Error::NotDelivered(request));
        }
        if t.replies.len() >= self.cfg.max_replies_per_thread {
            return Err(Error::ReplyLimit {
                request,
                max: self.cfg.max_replies_per_thread,
            });
        }
        use ReplyKind as K;
        use RequestStatus as S;
        let next = match (role, payload.kind, status) {
            (Role::Recipient, K::Accept, S::Open) => S::Accepted,
            (Role::Recipient, K::Propose, S::Open | S::Proposed) => S::Proposed,
            (Role::Recipient, K::Decline, S::Open | S::Accepted | S::Proposed) => S::Declined,
            (Role::Recipient, K::Resolve, S::Open | S::Accepted) => S::Resolved,
            (Role::Requester, K::Accept, S::Proposed) => S::Accepted,
            (Role::Requester, K::Decline, S::Proposed) => S::Declined,
            _ => {
                return Err(Error::InvalidTransition {
                    request,
                    role,
                    kind: payload.kind,
                    status,
                });
            }
        };
        let other = if role == Role::Recipient {
            t.requester.clone()
        } else {
            t.recipient.clone()
        };
        let requester = t.requester.clone();

        let id = self.alloc();
        let t = self.threads.get_mut(&request).expect("checked above");
        t.status = next;
        t.reply_keys.insert((from.clone(), key), t.replies.len());
        t.replies.push(ReplyRecord {
            id,
            from: from.clone(),
            payload: payload.clone(),
        });
        if next == S::Proposed || next.is_terminal() {
            self.release_wait(&requester, request);
        }
        let d = Delivery {
            id,
            from: Origin::Task(from.clone()),
            correlation: Some(request),
            body: DeliveryBody::Reply(payload),
            attempt: 0,
        };
        self.push_delivery(&other, d);
        Ok(Sent { id, duplicate: false })
    }

    fn cancel(&mut self, from: &TaskId, request: MessageId) -> Result<bool> {
        self.require_active(from)?;
        let t = self.threads.get(&request).ok_or(Error::UnknownRequest(request))?;
        if t.requester != *from {
            return Err(Error::NotRequester(request));
        }
        match t.status {
            RequestStatus::Cancelled => Ok(false),
            s if s.is_terminal() => Err(Error::RequestClosed { request, status: s }),
            _ => {
                self.close(request, RequestStatus::Cancelled, false, true);
                Ok(true)
            }
        }
    }

    fn wait_on(&mut self, from: &TaskId, request: MessageId) -> Result<()> {
        self.require_active(from)?;
        let t = self.threads.get(&request).ok_or(Error::UnknownRequest(request))?;
        if t.requester != *from {
            return Err(Error::NotRequester(request));
        }
        if !matches!(t.status, RequestStatus::Open | RequestStatus::Accepted) {
            return Err(Error::NotWaitable {
                request,
                status: t.status,
            });
        }
        let on = t.recipient.clone();
        if self.waits.get(from).is_some_and(|s| s.contains(&request)) {
            return Ok(());
        }
        if let Some(path) = self.would_cycle(from, &on) {
            return Err(Error::DependencyCycle(path));
        }
        self.add_wait(from, request, &on);
        Ok(())
    }

    fn poll(&mut self, task: &TaskId, max: usize) -> Result<Vec<Delivery>> {
        self.require_active(task)?;
        let mut out = Vec::new();
        let mut delivered_requests = Vec::new();
        let entry = self.tasks.get_mut(task).expect("active task has an entry");
        while out.len() < max {
            let Some(mut d) = entry.inbox.pending.pop_front() else {
                break;
            };
            d.attempt += 1;
            if matches!(d.body, DeliveryBody::Request { .. }) {
                delivered_requests.push(d.id);
            }
            out.push(d.clone());
            entry.inbox.inflight.push(d);
        }
        for id in delivered_requests {
            if let Some(t) = self.threads.get_mut(&id) {
                t.delivered = true;
            }
        }
        Ok(out)
    }

    fn ack(&mut self, task: &TaskId, ids: &[MessageId]) -> Result<usize> {
        self.require_active(task)?;
        let entry = self.tasks.get_mut(task).expect("active task has an entry");
        let before = entry.inbox.inflight.len();
        entry.inbox.inflight.retain(|d| !ids.contains(&d.id));
        Ok(before - entry.inbox.inflight.len())
    }

    fn view(&self, id: MessageId, t: &Thread) -> ThreadView {
        ThreadView {
            id,
            requester: t.requester.clone(),
            recipient: t.recipient.clone(),
            payload: t.payload.clone(),
            status: t.status,
            blocking: t.blocking,
            created_at_ms: t.created_at_ms,
            deadline_at_ms: t.deadline_at_ms,
            delivered: t.delivered,
            replies: t
                .replies
                .iter()
                .map(|r| ReplyView {
                    id: r.id,
                    from: r.from.clone(),
                    payload: r.payload.clone(),
                })
                .collect(),
        }
    }
}

// ---- public API ----------------------------------------------------------------------------

/// Host-owned broker for one session. Cloning shares the same state. Workers never get a `Broker`;
/// they get a [`TaskHandle`] minted by [`Broker::register_task`].
#[derive(Clone)]
pub struct Broker {
    shared: Arc<Shared>,
}

impl Broker {
    pub fn new(session: SessionId, cfg: Config) -> Self {
        Self::with_clock(session, cfg, Arc::new(SystemClock::new()))
    }

    pub fn with_clock(session: SessionId, cfg: Config, clock: Arc<dyn Clock>) -> Self {
        let state = State {
            cfg,
            clock,
            next_id: 0,
            tasks: HashMap::new(),
            threads: BTreeMap::new(),
            request_keys: HashMap::new(),
            waits: HashMap::new(),
            events: VecDeque::new(),
            dropped_events: 0,
        };
        Self {
            shared: Arc::new(Shared {
                session,
                state: Mutex::new(state),
            }),
        }
    }

    pub fn session(&self) -> &SessionId {
        &self.shared.session
    }

    /// Register a worker and mint the capability that authenticates it. The handle is the only way to
    /// send as `task`; the sender of every request and reply is taken from it, never from payload.
    /// A task id is single-use: a retried worker needs a new id.
    pub fn register_task(&self, task: TaskId) -> Result<TaskHandle> {
        let mut st = self.shared.lock();
        if st.tasks.contains_key(&task) {
            return Err(Error::TaskAlreadyRegistered(task));
        }
        if st.tasks.len() >= st.cfg.max_tasks {
            return Err(Error::TaskLimit { max: st.cfg.max_tasks });
        }
        st.tasks.insert(
            task.clone(),
            TaskEntry {
                active: true,
                inbox: Inbox::default(),
            },
        );
        Ok(TaskHandle {
            task,
            shared: Arc::clone(&self.shared),
        })
    }

    /// Revoke a task (finished, cancelled, crashed). Its handle stops working, its inbox is dropped,
    /// requests it sent are cancelled, requests addressed to it become `Unavailable` and the
    /// requesters are told. Idempotent. Returns the number of exchanges closed.
    pub fn retire_task(&self, task: &TaskId) -> Result<usize> {
        let mut st = self.shared.lock();
        let entry = st
            .tasks
            .get_mut(task)
            .ok_or_else(|| Error::UnknownRecipient(task.clone()))?;
        if !entry.active {
            return Ok(0);
        }
        entry.active = false;
        entry.inbox = Inbox::default();
        let open: Vec<MessageId> = st
            .threads
            .iter()
            .filter(|(_, t)| !t.status.is_terminal() && (t.requester == *task || t.recipient == *task))
            .map(|(id, _)| *id)
            .collect();
        for id in &open {
            let (requester, recipient) = {
                let t = &st.threads[id];
                (t.requester.clone(), t.recipient.clone())
            };
            if requester == *task {
                st.close(*id, RequestStatus::Cancelled, false, true);
            } else {
                st.close(*id, RequestStatus::Unavailable, true, false);
                st.push_event(Event::OwnerUnavailable {
                    request: *id,
                    requester,
                    owner: recipient,
                });
            }
        }
        Ok(open.len())
    }

    /// Time out every open exchange past its deadline. Call periodically. Returns the timed-out ids.
    pub fn sweep(&self) -> Vec<MessageId> {
        let mut st = self.shared.lock();
        let now = st.clock.now_ms();
        let due: Vec<MessageId> = st
            .threads
            .iter()
            .filter(|(_, t)| !t.status.is_terminal() && t.deadline_at_ms <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in &due {
            let (requester, owner) = {
                let t = &st.threads[id];
                (t.requester.clone(), t.recipient.clone())
            };
            st.close(*id, RequestStatus::TimedOut, true, true);
            st.push_event(Event::DeadlineExceeded {
                request: *id,
                requester,
                owner,
            });
        }
        due
    }

    /// Take queued host events (blocked/unblocked waiters, deadline and owner failures).
    pub fn drain_events(&self) -> Vec<Event> {
        self.shared.lock().events.drain(..).collect()
    }

    /// Move every unacknowledged delivery of `task` back to its queue so the next poll redelivers it
    /// (`attempt` increases). Call after a worker crash or restart. Returns the number requeued.
    pub fn requeue_unacked(&self, task: &TaskId) -> usize {
        let mut st = self.shared.lock();
        let Some(e) = st.tasks.get_mut(task) else { return 0 };
        if !e.active {
            return 0;
        }
        let n = e.inbox.inflight.len();
        let mut back: Vec<Delivery> = std::mem::take(&mut e.inbox.inflight);
        back.sort_by_key(|d| d.id);
        for d in back.into_iter().rev() {
            e.inbox.pending.push_front(d);
        }
        n
    }

    /// One exchange, for the parent and the UI.
    pub fn thread(&self, id: MessageId) -> Option<ThreadView> {
        let st = self.shared.lock();
        st.threads.get(&id).map(|t| st.view(id, t))
    }

    /// All retained exchanges in id order.
    pub fn threads(&self) -> Vec<ThreadView> {
        let st = self.shared.lock();
        st.threads.iter().map(|(id, t)| st.view(*id, t)).collect()
    }

    /// Non-terminal exchanges `owner` has to answer, oldest first. Lets the supervisor decide what to
    /// do when the owner is cancelled or stuck.
    pub fn open_requests_for_owner(&self, owner: &TaskId) -> Vec<ThreadView> {
        let st = self.shared.lock();
        st.threads
            .iter()
            .filter(|(_, t)| t.recipient == *owner && !t.status.is_terminal())
            .map(|(id, t)| st.view(*id, t))
            .collect()
    }

    /// Non-terminal exchanges `requester` started, oldest first.
    pub fn open_requests_from(&self, requester: &TaskId) -> Vec<ThreadView> {
        let st = self.shared.lock();
        st.threads
            .iter()
            .filter(|(_, t)| t.requester == *requester && !t.status.is_terminal())
            .map(|(id, t)| st.view(*id, t))
            .collect()
    }

    /// Requests a task is currently blocked on.
    pub fn blocked_on(&self, task: &TaskId) -> Vec<MessageId> {
        self.shared
            .lock()
            .waits
            .get(task)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn stats(&self) -> Stats {
        let st = self.shared.lock();
        Stats {
            tasks: st.tasks.len(),
            active_tasks: st.tasks.values().filter(|e| e.active).count(),
            threads: st.threads.len(),
            open_threads: st.threads.values().filter(|t| !t.status.is_terminal()).count(),
            dropped_events: st.dropped_events,
        }
    }
}

/// Worker-side capability. Everything done through it is attributed to its task. Cheap to clone;
/// all clones share the same authority and stop working together when the task is retired.
#[derive(Clone)]
pub struct TaskHandle {
    task: TaskId,
    shared: Arc<Shared>,
}

impl TaskHandle {
    pub fn task(&self) -> &TaskId {
        &self.task
    }

    pub fn session(&self) -> &SessionId {
        &self.shared.session
    }

    /// Send a request to a sibling. Idempotent on `req.key`.
    pub fn request(&self, req: SendRequest) -> Result<Sent> {
        self.shared.lock().request(&self.task, req)
    }

    /// Reply to the request `request` (its id is the correlation id). Idempotent on `key`.
    pub fn reply(&self, key: ClientKey, request: MessageId, payload: ReplyPayload) -> Result<Sent> {
        self.shared.lock().reply(&self.task, key, request, payload)
    }

    /// Withdraw a request this task sent. `Ok(true)` if it was cancelled now, `Ok(false)` if it already was.
    pub fn cancel(&self, request: MessageId) -> Result<bool> {
        self.shared.lock().cancel(&self.task, request)
    }

    /// Block on a request this task sent (dependency wait). Cycle-checked, idempotent. The supervisor
    /// learns of it via [`Event::Blocked`] and may release the execution slot.
    pub fn wait_on(&self, request: MessageId) -> Result<()> {
        self.shared.lock().wait_on(&self.task, request)
    }

    /// Take up to `max` deliveries. Call at a safe turn boundary. Items stay in flight until acked.
    pub fn poll(&self, max: usize) -> Result<Vec<Delivery>> {
        self.shared.lock().poll(&self.task, max)
    }

    /// Acknowledge that deliveries reached the model. Unknown or already-acked ids are ignored.
    /// Returns how many were newly acknowledged.
    pub fn ack(&self, ids: &[MessageId]) -> Result<usize> {
        self.shared.lock().ack(&self.task, ids)
    }

    /// Status of an exchange this task participates in.
    pub fn status(&self, request: MessageId) -> Result<RequestStatus> {
        let st = self.shared.lock();
        st.require_active(&self.task)?;
        let t = st.threads.get(&request).ok_or(Error::UnknownRequest(request))?;
        if t.requester != self.task && t.recipient != self.task {
            return Err(Error::NotParticipant(request));
        }
        Ok(t.status)
    }

    /// Requests this task is currently blocked on.
    pub fn blocked_on(&self) -> Result<Vec<MessageId>> {
        let st = self.shared.lock();
        st.require_active(&self.task)?;
        Ok(st
            .waits
            .get(&self.task)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default())
    }
}
