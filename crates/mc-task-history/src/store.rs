//! Storage boundary. `mc-db` keeps the rows; this trait is what a history adapter implements.
//!
//! On SQLite, inside one `Database::transaction`: look up `(session_id, event_key)` first.
//! If the payload matches, return that row and do not call `mc_db::history::next_seq`.
//! If the key is new, run [`check_append`](crate::check_append), then `next_seq`, then `INSERT`.
//! A different payload for the same key writes nothing.

use crate::error::Result;
use crate::id::{Seq, SessionId};
use crate::query::{Query, TaskQuery};
use crate::record::{Draft, HistoryRecord};

/// One accepted append. `duplicate` is true when the `event_key` was already stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appended {
    pub record: HistoryRecord,
    pub duplicate: bool,
}

/// One page. `applied_limit` is the requested limit. `next_seq` is set when another row matches
/// beyond this page; pass it as `after` to continue. A short page has `next_seq: None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub records: Vec<HistoryRecord>,
    pub applied_limit: u32,
    pub next_seq: Option<Seq>,
}

/// Session-scoped history. Implementations must not return a row from another session.
pub trait HistoryStore {
    /// Validate, deduplicate, and append. Assign `seq` only for a new key.
    fn append(&mut self, session: &SessionId, draft: Draft) -> Result<Appended>;

    /// Filter and keyset-page the event log.
    fn query(&self, query: &Query) -> Result<Page>;

    /// Latest row of each task, then filter and keyset-page those rows.
    fn tasks(&self, query: &TaskQuery) -> Result<Page>;

    /// One row. `Ok(None)` when this session has no such `seq`.
    fn get(&self, session: &SessionId, seq: Seq) -> Result<Option<HistoryRecord>>;
}

/// Remaining reservation on open attempts. Terminal rows contribute nothing, so a retry
/// does not keep the previous attempt's reservation.
pub fn open_reserved_tokens<'a>(latest: impl IntoIterator<Item = &'a HistoryRecord>) -> u64 {
    latest
        .into_iter()
        .filter(|record| !record.phase.is_terminal())
        .map(|record| record.budget.reserved_tokens.saturating_sub(record.budget.spent_tokens))
        .sum()
}
