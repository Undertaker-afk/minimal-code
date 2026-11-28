//! In-process, bounded, session-scoped task inbox broker (PLAN.md §21.3.6).
//!
//! The host creates one [`Broker`] per session and mints a [`TaskHandle`] per worker with
//! [`Broker::register_task`]. The handle is the authentication: the sender of every request and
//! reply is the handle's task, never a field in the payload. A transport that fronts separate worker
//! processes holds one handle per authenticated connection and forwards frames to it.
//!
//! Model: a request opens an *exchange* keyed by the request's [`MessageId`] (the correlation id).
//! The recipient answers with accept, propose, decline or resolve (with commit and verification
//! evidence for API changes); the requester may only accept or decline a proposal. Deliveries are
//! two-phase (`poll` then `ack`), so unacknowledged items can be requeued after a crash and arrive
//! with a higher `attempt`. Sends and replies are idempotent on a client key. Queues, payloads,
//! replies, open requests and retained exchanges are all capped.
//!
//! Dependency waits are explicit ([`SendRequest::blocking`], [`TaskHandle::wait_on`]); cycles are
//! rejected before any wait is recorded, and [`Event::Blocked`]/[`Event::Unblocked`] tell the
//! supervisor when an execution slot can be released or must be reclaimed.
//!
//! Out of scope here (see the follow-up list in the commit message and hand-off notes): framing and
//! transport, journaling/restart recovery, host Git promotion of the pinned commit, and orchestration
//! (when to wake a task, parent dispute resolution). Messages carry no permissions.

mod broker;
mod error;
mod types;

pub use broker::{Broker, Clock, ManualClock, SystemClock, TaskHandle};
pub use error::{Error, Result};
pub use types::*;
