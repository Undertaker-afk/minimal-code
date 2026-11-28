//! Error type shared by the broker and worker handles.

use std::fmt;

use crate::types::{MessageId, ReplyKind, RequestStatus, Role, TaskId};

/// Everything the broker can refuse. Variants are specific so a transport layer can map them to
/// stable wire codes without parsing text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// An identifier (task, session, client key) failed validation. Holds the identifier kind.
    InvalidId(&'static str),
    /// A payload field was empty, contained NUL, or had the wrong shape.
    InvalidPayload(String),
    /// The payload exceeds the configured byte cap.
    PayloadTooLarge { max: usize, got: usize },
    /// `register_task` was called for a task that is already registered (active or retired).
    TaskAlreadyRegistered(TaskId),
    /// The session already holds the maximum number of tasks.
    TaskLimit { max: usize },
    /// The handle's task was retired by the host. Every call on the handle fails.
    HandleRevoked,
    /// Recipient was never registered in this session.
    UnknownRecipient(TaskId),
    /// Recipient was registered but has been retired.
    RecipientUnavailable(TaskId),
    /// A task addressed a request to itself.
    SelfRequest,
    /// The recipient already holds the maximum number of undelivered or unacknowledged requests.
    InboxFull { recipient: TaskId, max: usize },
    /// The sender already has the maximum number of open requests.
    TooManyOpenRequests { max: usize },
    /// The broker retains the maximum number of exchanges and none is closed enough to evict.
    ThreadLimit { max: usize },
    /// The exchange already holds the maximum number of replies.
    ReplyLimit { request: MessageId, max: usize },
    /// The correlation id is not a known request (never issued, a reply id, or evicted).
    UnknownRequest(MessageId),
    /// The caller is neither the requester nor the recipient of the exchange.
    NotParticipant(MessageId),
    /// The recipient replied before the request was delivered to it.
    NotDelivered(MessageId),
    /// The exchange is already closed.
    RequestClosed { request: MessageId, status: RequestStatus },
    /// The reply is not allowed from this role in this status.
    InvalidTransition {
        request: MessageId,
        role: Role,
        kind: ReplyKind,
        status: RequestStatus,
    },
    /// The same client key was reused for different content.
    IdempotencyConflict,
    /// Blocking would create a wait cycle. The path starts and ends at the would-be waiter.
    DependencyCycle(Vec<TaskId>),
    /// A wait cannot be registered in the request's current status.
    NotWaitable { request: MessageId, status: RequestStatus },
    /// A wait was requested by a task that did not send the request.
    NotRequester(MessageId),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidId(what) => write!(f, "invalid {what} id"),
            Error::InvalidPayload(why) => write!(f, "invalid payload: {why}"),
            Error::PayloadTooLarge { max, got } => write!(f, "payload is {got} bytes, cap is {max}"),
            Error::TaskAlreadyRegistered(t) => write!(f, "task {t} is already registered"),
            Error::TaskLimit { max } => write!(f, "session task limit {max} reached"),
            Error::HandleRevoked => f.write_str("task handle is revoked"),
            Error::UnknownRecipient(t) => write!(f, "unknown recipient {t}"),
            Error::RecipientUnavailable(t) => write!(f, "recipient {t} is unavailable"),
            Error::SelfRequest => f.write_str("a task cannot send a request to itself"),
            Error::InboxFull { recipient, max } => write!(f, "inbox of {recipient} is full ({max})"),
            Error::TooManyOpenRequests { max } => write!(f, "sender already has {max} open requests"),
            Error::ThreadLimit { max } => write!(f, "exchange limit {max} reached"),
            Error::ReplyLimit { request, max } => write!(f, "request {request} already has {max} replies"),
            Error::UnknownRequest(id) => write!(f, "unknown request {id}"),
            Error::NotParticipant(id) => write!(f, "not a participant of {id}"),
            Error::NotDelivered(id) => write!(f, "request {id} has not been delivered yet"),
            Error::RequestClosed { request, status } => write!(f, "request {request} is closed ({status:?})"),
            Error::InvalidTransition {
                request,
                role,
                kind,
                status,
            } => {
                write!(f, "{role:?} cannot {kind:?} request {request} while {status:?}")
            }
            Error::IdempotencyConflict => f.write_str("client key reused with different content"),
            Error::DependencyCycle(path) => {
                f.write_str("dependency cycle: ")?;
                for (i, t) in path.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" -> ")?;
                    }
                    write!(f, "{t}")?;
                }
                Ok(())
            }
            Error::NotWaitable { request, status } => write!(f, "cannot wait on {request} while {status:?}"),
            Error::NotRequester(id) => write!(f, "not the requester of {id}"),
        }
    }
}

impl std::error::Error for Error {}

/// Crate result alias.
pub type Result<T> = std::result::Result<T, Error>;
