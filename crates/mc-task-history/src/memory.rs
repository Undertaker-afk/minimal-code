//! In-memory [`HistoryStore`](crate::HistoryStore). Tests and callers without `minimal.db` use this.
//! It assigns `seq` the same way `mc_db::history::next_seq` does: per session, from 1, only when
//! the insert will happen, and never for an idempotent replay.

use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::id::{EventKey, Seq, SessionId, TaskId};
use crate::query::{self, Query, TaskQuery};
use crate::record::{self, Draft, HistoryRecord};
use crate::rules::check_append;
use crate::store::{Appended, HistoryStore, Page};

/// Default cap on rows kept for one session.
pub const DEFAULT_CAPACITY: usize = 10_000;

/// Process-local history. The cap is the resource boundary exercised by the storage tests.
#[derive(Clone, Debug)]
pub struct MemoryHistory {
    capacity: usize,
    sessions: HashMap<SessionId, Log>,
}

#[derive(Clone, Debug, Default)]
struct Log {
    /// Next `seq` to assign. Starts at 1. Replays do not advance it.
    next_seq: u64,
    records: Vec<HistoryRecord>,
    by_key: HashMap<EventKey, usize>,
    latest: HashMap<TaskId, usize>,
}

impl MemoryHistory {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    /// `capacity` is the number of new rows one session may store. The boundary value succeeds;
    /// the next new row is [`Error::Capacity`].
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            sessions: HashMap::new(),
        }
    }
}

impl Default for MemoryHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStore for MemoryHistory {
    fn append(&mut self, session: &SessionId, draft: Draft) -> Result<Appended> {
        let draft = record::prepare(draft)?;
        let capacity = self.capacity;
        let log = self.sessions.entry(session.clone()).or_default();
        if let Some(&index) = log.by_key.get(&draft.event_key) {
            let stored = &log.records[index];
            if stored.same_payload(&draft) {
                return Ok(Appended {
                    record: stored.clone(),
                    duplicate: true,
                });
            }
            return Err(Error::IdempotencyConflict);
        }
        let latest = log.latest.get(&draft.task_id).map(|&index| &log.records[index]);
        check_append(latest, &draft)?;
        if log.records.len() >= capacity {
            return Err(Error::Capacity { max: capacity });
        }
        let raw = log.next_seq.max(1);
        let seq = Seq::from_raw(raw).ok_or(Error::InvalidField {
            field: "seq",
            reason: "exceeds i64",
        })?;
        log.next_seq = seq.get().saturating_add(1);
        let record = HistoryRecord {
            session_id: session.clone(),
            seq,
            event_key: draft.event_key.clone(),
            task_id: draft.task_id.clone(),
            attempt_id: draft.attempt_id,
            recorded_at_ms: draft.recorded_at_ms,
            kind: draft.kind,
            phase: draft.phase,
            role: draft.role,
            title: draft.title,
            model: draft.model,
            provider: draft.provider,
            sandbox: draft.sandbox,
            branch: draft.branch,
            checks: draft.checks,
            budget: draft.budget,
            transcript_ref: draft.transcript_ref,
            diff_ref: draft.diff_ref,
            reason: draft.reason,
        };
        let index = log.records.len();
        log.by_key.insert(draft.event_key, index);
        log.latest.insert(draft.task_id, index);
        log.records.push(record.clone());
        Ok(Appended {
            record,
            duplicate: false,
        })
    }

    fn query(&self, query: &Query) -> Result<Page> {
        query::check_limit(query.limit)?;
        let Some(log) = self.sessions.get(&query.session_id) else {
            return Ok(empty(query.limit));
        };
        let rows = log
            .records
            .iter()
            .filter(|record| record.session_id == query.session_id)
            .filter(|record| query.task_id.as_ref().is_none_or(|id| id == &record.task_id))
            .filter(|record| query.attempt_id.as_ref().is_none_or(|id| id == &record.attempt_id))
            .filter(|record| {
                query
                    .phases
                    .as_ref()
                    .is_none_or(|values| values.contains(&record.phase))
            })
            .filter(|record| query.kinds.as_ref().is_none_or(|values| values.contains(&record.kind)))
            .filter(|record| query.roles.as_ref().is_none_or(|values| values.contains(&record.role)))
            .cloned()
            .collect();
        Ok(paginate(rows, query.order, query.after, query.limit))
    }

    fn tasks(&self, query: &TaskQuery) -> Result<Page> {
        query::check_limit(query.limit)?;
        let Some(log) = self.sessions.get(&query.session_id) else {
            return Ok(empty(query.limit));
        };
        let rows = log
            .latest
            .values()
            .map(|&index| &log.records[index])
            .filter(|record| record.session_id == query.session_id)
            .filter(|record| {
                query
                    .phases
                    .as_ref()
                    .is_none_or(|values| values.contains(&record.phase))
            })
            .filter(|record| query.roles.as_ref().is_none_or(|values| values.contains(&record.role)))
            .cloned()
            .collect();
        Ok(paginate(rows, query.order, query.after, query.limit))
    }

    fn get(&self, session: &SessionId, seq: Seq) -> Result<Option<HistoryRecord>> {
        let Some(log) = self.sessions.get(session) else {
            return Ok(None);
        };
        Ok(log
            .records
            .iter()
            .find(|record| record.seq == seq && &record.session_id == session)
            .cloned())
    }
}

fn empty(limit: u32) -> Page {
    Page {
        records: Vec::new(),
        applied_limit: limit,
        next_seq: None,
    }
}

fn paginate(mut rows: Vec<HistoryRecord>, order: crate::query::Order, after: Option<Seq>, limit: u32) -> Page {
    match order {
        crate::query::Order::SeqAsc => {
            rows.sort_by_key(|record| record.seq);
            if let Some(after) = after {
                rows.retain(|record| record.seq > after);
            }
        }
        crate::query::Order::SeqDesc => {
            rows.sort_by_key(|record| std::cmp::Reverse(record.seq));
            if let Some(after) = after {
                rows.retain(|record| record.seq < after);
            }
        }
    }
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next_seq = if more {
        rows.last().map(|record| record.seq)
    } else {
        None
    };
    Page {
        records: rows,
        applied_limit: limit,
        next_seq,
    }
}
