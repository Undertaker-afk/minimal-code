//! Identifiers, payloads, deliveries, views and configuration.

use std::fmt;

use crate::error::{Error, Result};

fn valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

macro_rules! ident {
    ($(#[$doc:meta])* $name:ident, $what:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Accepts 1..=64 ASCII alphanumerics and `. _ - :`.
            pub fn new(s: impl Into<String>) -> Result<Self> {
                let s = s.into();
                if valid_ident(&s) { Ok(Self(s)) } else { Err(Error::InvalidId($what)) }
            }

            /// The validated text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

ident!(
    /// Identifies one worker task inside a session. Assigned by the supervisor, never by a worker.
    TaskId,
    "task"
);
ident!(
    /// Identifies the session a broker serves.
    SessionId,
    "session"
);
ident!(
    /// Sender-chosen idempotency key. Reusing it with identical content is a no-op; with different
    /// content it is an error. Scoped per sender (requests) or per sender and exchange (replies).
    ClientKey,
    "client key"
);

/// Broker-assigned monotonic id of a request, reply or system notice. A request id doubles as the
/// correlation id of everything in its exchange.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId(pub(crate) u64);

impl MessageId {
    /// Numeric value for journaling and wire frames.
    pub fn get(self) -> u64 {
        self.0
    }

    /// Rebuild an id read from a frame or journal. Unknown ids are simply refused by the broker
    /// (`UnknownRequest`), so this grants no authority.
    pub fn from_raw(n: u64) -> Self {
        Self(n)
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "m{}", self.0)
    }
}

/// Who a delivery came from. Task origins come from the sender handle, never from payload bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Task(TaskId),
    /// System notices (timeouts, retirement).
    Host,
}

/// An API dependency request (PLAN 21.3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiChange {
    /// Affected path or symbol.
    pub target: String,
    pub proposed_signature: String,
    pub required_behavior: String,
    pub acceptance_check: String,
}

/// What a task asks of a sibling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestPayload {
    ApiChange(ApiChange),
    Question { text: String },
    Offer { text: String },
}

/// Answer type. The recipient may use any; the requester may only accept or decline a proposal.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ReplyKind {
    Accept,
    Propose,
    Decline,
    Resolve,
}

/// Proof attached to a resolution. For an [`ApiChange`] both fields are required. The broker only
/// checks shape; the host Git service (follow-up) verifies that the commit exists and is owned.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Evidence {
    /// Immutable commit id, 7..=64 hex digits.
    pub commit: Option<String>,
    /// Verification result, e.g. the command run and its outcome.
    pub verification: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyPayload {
    pub kind: ReplyKind,
    pub body: String,
    pub evidence: Option<Evidence>,
}

impl ReplyPayload {
    pub fn new(kind: ReplyKind, body: impl Into<String>) -> Self {
        Self {
            kind,
            body: body.into(),
            evidence: None,
        }
    }

    pub fn resolve_with(body: impl Into<String>, commit: impl Into<String>, verification: impl Into<String>) -> Self {
        Self {
            kind: ReplyKind::Resolve,
            body: body.into(),
            evidence: Some(Evidence {
                commit: Some(commit.into()),
                verification: Some(verification.into()),
            }),
        }
    }
}

/// Lifecycle of one exchange.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RequestStatus {
    /// Sent, no reply yet.
    Open,
    /// Recipient accepted; resolution pending.
    Accepted,
    /// Recipient proposed an alternative; the requester must accept or decline it.
    Proposed,
    /// Terminal: declined by the recipient, or the requester rejected a proposal.
    Declined,
    /// Terminal: recipient resolved with evidence.
    Resolved,
    /// Terminal: withdrawn by the requester, or the requester was retired.
    Cancelled,
    /// Terminal: the deadline passed.
    TimedOut,
    /// Terminal: the recipient was retired.
    Unavailable,
}

impl RequestStatus {
    pub fn is_terminal(self) -> bool {
        !matches!(
            self,
            RequestStatus::Open | RequestStatus::Accepted | RequestStatus::Proposed
        )
    }
}

/// A participant's role in one exchange.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Requester,
    Recipient,
}

/// Parameters of [`TaskHandle::request`](crate::TaskHandle::request).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendRequest {
    pub key: ClientKey,
    pub to: TaskId,
    pub payload: RequestPayload,
    /// Register a dependency wait atomically with the send (cycle-checked).
    pub blocking: bool,
    /// Relative deadline in ms; `None` uses the broker default. Clamped to the broker maximum.
    pub deadline_ms: Option<u64>,
}

/// Result of an idempotent send.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub id: MessageId,
    /// True if the client key was used before with identical content; nothing new was stored.
    pub duplicate: bool,
}

/// Body of one delivery to a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryBody {
    Request {
        payload: RequestPayload,
        blocking: bool,
        deadline_at_ms: u64,
    },
    Reply(ReplyPayload),
    /// The exchange ended without a reply from the other side (cancelled, timed out, unavailable).
    Closed(RequestStatus),
}

/// One item handed to a worker at a turn boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub id: MessageId,
    pub from: Origin,
    /// Request id of the exchange; `None` only for a request itself.
    pub correlation: Option<MessageId>,
    pub body: DeliveryBody,
    /// 1 on first delivery, incremented each time an unacknowledged delivery is handed out again.
    pub attempt: u32,
}

/// Host-visible notifications the supervisor acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// `task` now waits on `request`, owned by `on`. The supervisor may release its execution slot.
    Blocked {
        task: TaskId,
        request: MessageId,
        on: TaskId,
    },
    /// The wait ended: the request closed or the recipient proposed an alternative.
    Unblocked { task: TaskId, request: MessageId },
    /// The request outlived its deadline. The parent should be told.
    DeadlineExceeded {
        request: MessageId,
        requester: TaskId,
        owner: TaskId,
    },
    /// The owner was retired while holding an open request. The parent should be told.
    OwnerUnavailable {
        request: MessageId,
        requester: TaskId,
        owner: TaskId,
    },
}

/// Read-only copy of one reply for inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyView {
    pub id: MessageId,
    pub from: TaskId,
    pub payload: ReplyPayload,
}

/// Read-only copy of one exchange, for the parent and the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadView {
    pub id: MessageId,
    pub requester: TaskId,
    pub recipient: TaskId,
    pub payload: RequestPayload,
    pub status: RequestStatus,
    pub blocking: bool,
    pub created_at_ms: u64,
    pub deadline_at_ms: u64,
    /// Whether the request has been handed to the recipient.
    pub delivered: bool,
    pub replies: Vec<ReplyView>,
}

/// Counters for diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Stats {
    pub tasks: usize,
    pub active_tasks: usize,
    pub threads: usize,
    pub open_threads: usize,
    pub dropped_events: u64,
}

/// Limits. All caps are enforced on every call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Total bytes of text in one request or reply payload.
    pub max_body_bytes: usize,
    /// Undelivered plus unacknowledged requests per recipient. Replies and notices are not counted:
    /// they are bounded by `max_replies_per_thread` and one notice per exchange side.
    pub max_inbox_depth: usize,
    pub max_open_requests_per_sender: usize,
    pub max_tasks: usize,
    /// Retained exchanges. Closed exchanges are evicted oldest-first; eviction forgets their client keys.
    pub max_threads: usize,
    pub max_replies_per_thread: usize,
    pub default_deadline_ms: u64,
    pub max_deadline_ms: u64,
    /// Host event queue bound; the oldest event is dropped on overflow and counted.
    pub max_events: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_body_bytes: 4096,
            max_inbox_depth: 16,
            max_open_requests_per_sender: 8,
            max_tasks: 64,
            max_threads: 1024,
            max_replies_per_thread: 8,
            default_deadline_ms: 10 * 60 * 1000,
            max_deadline_ms: 60 * 60 * 1000,
            max_events: 256,
        }
    }
}

// ---- validation ----------------------------------------------------------------------------

fn text(field: &str, s: &str, required: bool) -> Result<usize> {
    if s.contains('\0') {
        return Err(Error::InvalidPayload(format!("{field} contains NUL")));
    }
    if required && s.trim().is_empty() {
        return Err(Error::InvalidPayload(format!("{field} is empty")));
    }
    Ok(s.len())
}

fn cap(total: usize, max: usize) -> Result<()> {
    if total > max {
        Err(Error::PayloadTooLarge { max, got: total })
    } else {
        Ok(())
    }
}

impl RequestPayload {
    pub(crate) fn validate(&self, max: usize) -> Result<()> {
        let total = match self {
            RequestPayload::ApiChange(a) => {
                text("target", &a.target, true)?
                    + text("proposed_signature", &a.proposed_signature, true)?
                    + text("required_behavior", &a.required_behavior, true)?
                    + text("acceptance_check", &a.acceptance_check, true)?
            }
            RequestPayload::Question { text: t } | RequestPayload::Offer { text: t } => text("text", t, true)?,
        };
        cap(total, max)
    }
}

impl ReplyPayload {
    pub(crate) fn validate(&self, request: &RequestPayload, max: usize) -> Result<()> {
        let api = matches!(request, RequestPayload::ApiChange(_));
        let mut total = text("body", &self.body, false)?;
        let body_required = self.kind != ReplyKind::Accept && !(self.kind == ReplyKind::Resolve && api);
        if body_required && self.body.trim().is_empty() {
            return Err(Error::InvalidPayload("body is empty".into()));
        }
        if self.kind != ReplyKind::Resolve && self.evidence.is_some() {
            return Err(Error::InvalidPayload("only a resolution carries evidence".into()));
        }
        if let Some(ev) = &self.evidence {
            if let Some(c) = &ev.commit {
                if !(7..=64).contains(&c.len()) || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::InvalidPayload("commit must be 7..=64 hex digits".into()));
                }
                total += c.len();
            }
            if let Some(v) = &ev.verification {
                total += text("verification", v, true)?;
            }
        }
        if self.kind == ReplyKind::Resolve && api {
            let ok = self
                .evidence
                .as_ref()
                .is_some_and(|e| e.commit.is_some() && e.verification.is_some());
            if !ok {
                return Err(Error::InvalidPayload(
                    "resolving an API change requires commit and verification".into(),
                ));
            }
        }
        cap(total, max)
    }
}
