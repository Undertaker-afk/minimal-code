//! Session task list for `minimal code` (PLAN.md §21.2.1).
//!
//! Pure, transport-free model of a persistent checklist: rows have stable ids,
//! one of four statuses, optional evidence or blocker, and an opaque child-task
//! reference. Clients apply incremental add/update/reorder ops against an
//! expected list revision; a stale revision is rejected rather than merged.
//! Every accepted op emits one self-contained event so a reconnecting client
//! can restore the list from a journal, and the model can render a compact
//! one-line summary or send only requested/changed rows to the model.
//!
//! Persistence, JSONL wiring, transport and client UI are deliberately out of
//! scope. The checklist records no Git or approval state: the supervisor owns
//! execution, Git operations and approvals.

mod item;
mod list;

pub use item::{ChecklistItem, ItemId, Status, TaskRef};
pub use list::{Checklist, ChildOutcome, Error, Event, EventKind, Op, Revision, Update};
