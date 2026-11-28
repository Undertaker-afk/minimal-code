//! Session-scoped task history for PLAN §21.3 and §23.3.
//!
//! A row is one durable fact about a task: a phase transition, a usage sample, or a sidebar
//! annotation (model, sandbox, branch, checks, transcript handle, diff handle). The transcript
//! and diff bodies stay in artifact storage. This crate stores the handles and the query.
//!
//! # Storage boundary
//!
//! `mc-db` owns `minimal.db`. The opt-in module is `mc_db::history::MODULE` (owner `history`,
//! table `history_records`, primary key `(session_id, seq)`). This crate ships no SQL and does
//! not open the database. [`HistoryStore`] is the persistence interface an adapter implements
//! on top of `Database::transaction` and `mc_db::history::next_seq`.
//!
//! `seq` is a positive per-session integer, assigned only when a new `event_key` is inserted.
//! Replaying the same key and the same payload returns the original row and must not call
//! `next_seq`. The same key with a different payload is [`Error::IdempotencyConflict`].
//!
//! Queries filter inside one session. Order is `seq` ascending or descending. The cursor is an
//! exclusive `seq`. `limit` is `1..=100`. [`HistoryStore::tasks`] is the latest row of each task
//! (`MAX(seq)` per `task_id`), then the same keyset.
//!
//! Query contract version: [`QUERY_CONTRACT_VERSION`].

mod error;
mod id;
mod memory;
mod query;
mod record;
mod rules;
mod store;

pub mod columns {
    //! `history_records` column names. Types and `CHECK` lists live in `mc-db`.

    pub const SESSION_ID: &str = "session_id";
    pub const SEQ: &str = "seq";
    pub const EVENT_KEY: &str = "event_key";
    pub const TASK_ID: &str = "task_id";
    pub const ATTEMPT_ID: &str = "attempt_id";
    pub const RECORDED_AT_MS: &str = "recorded_at_ms";
    pub const KIND: &str = "kind";
    pub const PHASE: &str = "phase";
    pub const ROLE: &str = "role";
    pub const TITLE: &str = "title";
    pub const MODEL: &str = "model";
    pub const PROVIDER: &str = "provider";
    pub const SANDBOX: &str = "sandbox";
    pub const BRANCH: &str = "branch";
    pub const CHECKS: &str = "checks";
    pub const RESERVED_TOKENS: &str = "reserved_tokens";
    pub const SPENT_TOKENS: &str = "spent_tokens";
    pub const RESERVED_USD_MICROS: &str = "reserved_usd_micros";
    pub const SPENT_USD_MICROS: &str = "spent_usd_micros";
    pub const TRANSCRIPT_REF: &str = "transcript_ref";
    pub const DIFF_REF: &str = "diff_ref";
    pub const REASON: &str = "reason";

    /// Every column, in `CREATE TABLE` order.
    pub const ALL: &[&str] = &[
        SESSION_ID,
        SEQ,
        EVENT_KEY,
        TASK_ID,
        ATTEMPT_ID,
        RECORDED_AT_MS,
        KIND,
        PHASE,
        ROLE,
        TITLE,
        MODEL,
        PROVIDER,
        SANDBOX,
        BRANCH,
        CHECKS,
        RESERVED_TOKENS,
        SPENT_TOKENS,
        RESERVED_USD_MICROS,
        SPENT_USD_MICROS,
        TRANSCRIPT_REF,
        DIFF_REF,
        REASON,
    ];
}

/// Agreed query contract with `mc-db` (`hist-store-boundary-1` / `-2` / `-3`).
pub const QUERY_CONTRACT_VERSION: u32 = 1;

/// `SchemaModule` owner. `mc-db` ships the module; this crate does not.
pub const SCHEMA_OWNER: &str = "history";

/// Table owned by that module.
pub const TABLE: &str = "history_records";

pub use error::{Error, Result};
pub use id::{AttemptId, EventKey, Seq, SessionId, TaskId};
pub use memory::{DEFAULT_CAPACITY, MemoryHistory};
pub use query::{DEFAULT_PAGE, Order, PAGE_MAX, PAGE_MIN, Query, TaskQuery, check_limit};
pub use record::{Budget, Checks, Draft, HistoryRecord, Phase, RecordKind, Role, Sandbox, prepare as prepare_draft};
pub use rules::{can_follow, check_append};
pub use store::{Appended, HistoryStore, Page, open_reserved_tokens};

/// Storage-boundary checks. Panics when `store` breaks the query contract.
///
/// `store` must be empty and must accept at least 12 new rows in one session.
pub mod contract {
    use super::*;

    /// Run the shared append, isolation, idempotency, filter, and keyset checks.
    pub fn check(store: &mut dyn HistoryStore) {
        let session = SessionId::new("sess-1").unwrap();
        let other = SessionId::new("sess-2").unwrap();
        let task = TaskId::new("task-1").unwrap();
        let task_b = TaskId::new("task-2").unwrap();
        let attempt = AttemptId::new("attempt-1").unwrap();
        let attempt_2 = AttemptId::new("attempt-2").unwrap();

        let rejected = draft(&task, &attempt, RecordKind::Usage, Phase::Queued, "e-open");
        assert!(matches!(store.append(&session, rejected), Err(Error::OpeningRequired)));
        assert!(store.query(&Query::new(session.clone())).unwrap().records.is_empty());

        let mut blank = draft(&task, &attempt, RecordKind::Transition, Phase::Queued, "e-blank");
        blank.title = "  ".into();
        assert!(matches!(
            store.append(&session, blank),
            Err(Error::InvalidField {
                field: "title",
                reason: "empty"
            })
        ));
        assert!(store.query(&Query::new(session.clone())).unwrap().records.is_empty());

        let phases = [
            Phase::Queued,
            Phase::Starting,
            Phase::Running,
            Phase::WaitingInput,
            Phase::Running,
            Phase::Succeeded,
        ];
        let mut drafts = Vec::new();
        for (index, phase) in phases.into_iter().enumerate() {
            let mut row = draft(&task, &attempt, RecordKind::Transition, phase, &format!("e{index}"));
            row.recorded_at_ms = index as u64;
            row.budget.reserved_tokens = 100;
            if matches!(index, 2 | 4 | 5) {
                row.budget.spent_tokens = 40;
            }
            drafts.push(row);
        }

        let mut seqs = Vec::new();
        for row in drafts.iter().take(4) {
            let appended = store.append(&session, row.clone()).unwrap();
            assert!(!appended.duplicate);
            seqs.push(appended.record.seq.get());
        }
        assert_eq!(seqs, [1, 2, 3, 4]);

        let mut page_query = Query::new(session.clone());
        page_query.limit = 2;
        let first_page = store.query(&page_query).unwrap();
        assert_eq!(first_page.applied_limit, 2);
        assert_eq!(seq_list(&first_page), [1, 2]);
        assert_eq!(first_page.next_seq.unwrap().get(), 2);

        for row in drafts.iter().skip(4) {
            let appended = store.append(&session, row.clone()).unwrap();
            assert!(!appended.duplicate);
        }

        page_query.after = first_page.next_seq;
        let mut seen = seq_list(&first_page);
        for _ in 0..8 {
            let page = store.query(&page_query).unwrap();
            assert!(page.records.len() <= 2);
            let seqs = seq_list(&page);
            assert!(seqs.iter().all(|seq| !seen.contains(seq)));
            let at_end = page.next_seq.is_none();
            if let Some(next) = page.next_seq {
                page_query.after = Some(next);
            }
            seen.extend(seqs);
            if at_end {
                break;
            }
        }
        assert_eq!(seen, [1, 2, 3, 4, 5, 6]);

        let mut backward = Query::new(session.clone());
        backward.order = Order::SeqDesc;
        backward.limit = 2;
        let mut descending = Vec::new();
        for _ in 0..8 {
            let page = store.query(&backward).unwrap();
            let seqs = seq_list(&page);
            if let Some(previous) = descending.last() {
                assert!(seqs.iter().all(|seq| seq < previous));
            }
            let at_end = page.next_seq.is_none();
            if let Some(next) = page.next_seq {
                backward.after = Some(next);
            }
            descending.extend(seqs);
            if at_end {
                break;
            }
        }
        assert_eq!(descending, [6, 5, 4, 3, 2, 1]);

        let replay = store.append(&session, drafts[0].clone()).unwrap();
        assert!(replay.duplicate);
        assert_eq!(replay.record.seq.get(), 1);
        assert_eq!(store.get(&session, replay.record.seq).unwrap().unwrap(), replay.record);

        let mut clash = drafts[0].clone();
        clash.title = "Other title".into();
        assert!(matches!(store.append(&session, clash), Err(Error::IdempotencyConflict)));
        assert_eq!(store.query(&wide(&session)).unwrap().records.len(), 6);

        let mut running = wide(&session);
        running.phases = Some(vec![Phase::Running]);
        running.limit = 1;
        let running_page = store.query(&running).unwrap();
        assert_eq!(seq_list(&running_page), [3]);
        running.after = running_page.next_seq;
        let running_rest = store.query(&running).unwrap();
        assert_eq!(seq_list(&running_rest), [5]);
        assert!(running_rest.next_seq.is_none());

        running.phases = Some(vec![]);
        running.after = None;
        running.limit = 100;
        assert!(store.query(&running).unwrap().records.is_empty());

        let mut missing = wide(&session);
        missing.after = Seq::from_raw(100);
        assert!(store.query(&missing).unwrap().records.is_empty());

        let mut foreign = drafts[0].clone();
        foreign.event_key = EventKey::new("other-1").unwrap();
        let foreign_row = store.append(&other, foreign).unwrap();
        assert_eq!(foreign_row.record.seq.get(), 1);
        assert!(
            store
                .query(&wide(&session))
                .unwrap()
                .records
                .iter()
                .all(|row| row.session_id == session)
        );
        assert_eq!(store.query(&wide(&session)).unwrap().records.len(), 6);
        assert_eq!(store.query(&wide(&other)).unwrap().records.len(), 1);
        let seq_one = Seq::from_raw(1).unwrap();
        assert_ne!(
            store.get(&session, seq_one).unwrap().unwrap().event_key,
            store.get(&other, seq_one).unwrap().unwrap().event_key
        );

        let mut limited = wide(&session);
        limited.limit = 101;
        assert!(matches!(
            store.query(&limited),
            Err(Error::PageLimit { max: 100, got: 101 })
        ));
        limited.limit = 0;
        assert!(matches!(
            store.query(&limited),
            Err(Error::PageLimit { max: 100, got: 0 })
        ));
        limited.limit = 100;
        let exact = store.query(&limited).unwrap();
        assert_eq!(exact.applied_limit, 100);
        assert!(exact.next_seq.is_none());

        let current = store.tasks(&TaskQuery::new(session.clone())).unwrap();
        assert_eq!(current.records.len(), 1);
        assert_eq!(current.records[0].phase, Phase::Succeeded);
        assert_eq!(current.records[0].task_id, task);
        assert_eq!(open_reserved_tokens(&current.records), 0);

        let mut closed = drafts[5].clone();
        closed.event_key = EventKey::new("closed").unwrap();
        closed.phase = Phase::Running;
        assert!(matches!(
            store.append(&session, closed),
            Err(Error::AttemptClosed {
                phase: Phase::Succeeded
            })
        ));

        let mut retry = drafts[0].clone();
        retry.event_key = EventKey::new("retry").unwrap();
        retry.attempt_id = attempt_2.clone();
        retry.budget.reserved_tokens = 80;
        retry.budget.spent_tokens = 0;
        let retried = store.append(&session, retry).unwrap();
        assert_eq!(retried.record.task_id, task);
        assert_eq!(retried.record.attempt_id, attempt_2);
        assert_ne!(retried.record.attempt_id, attempt);

        let mut second = draft(&task_b, &attempt, RecordKind::Transition, Phase::Queued, "task-b");
        second.role = Role::Explore;
        second.budget.reserved_tokens = 10;
        store.append(&session, second).unwrap();

        let mut newest_first = TaskQuery::new(session.clone());
        newest_first.limit = 1;
        let newest = store.tasks(&newest_first).unwrap();
        assert_eq!(newest.records.len(), 1);
        assert_eq!(newest.records[0].task_id, task_b);
        newest_first.after = newest.next_seq;
        let older = store.tasks(&newest_first).unwrap();
        assert_eq!(older.records.len(), 1);
        assert_eq!(older.records[0].task_id, task);
        assert_eq!(older.records[0].attempt_id, attempt_2);
        assert!(older.next_seq.is_none());

        let open = store.tasks(&TaskQuery::new(session.clone())).unwrap();
        assert_eq!(open_reserved_tokens(&open.records), 90);

        let mut explore = TaskQuery::new(session.clone());
        explore.roles = Some(vec![Role::Explore]);
        let explore_page = store.tasks(&explore).unwrap();
        assert_eq!(explore_page.records.len(), 1);
        assert_eq!(explore_page.records[0].task_id, task_b);

        let mut stuck = draft(&task_b, &attempt, RecordKind::Usage, Phase::Running, "usage-bad");
        stuck.role = Role::Explore;
        assert!(matches!(
            store.append(&session, stuck),
            Err(Error::Frozen { field: "phase" })
        ));

        let mut spent = draft(&task_b, &attempt, RecordKind::Usage, Phase::Queued, "usage-ok");
        spent.role = Role::Explore;
        spent.budget.reserved_tokens = 10;
        spent.budget.spent_tokens = 4;
        let updated = store.append(&session, spent).unwrap();
        assert!(!updated.duplicate);
        assert_eq!(updated.record.phase, Phase::Queued);
        assert_eq!(
            store
                .get(&session, updated.record.seq)
                .unwrap()
                .unwrap()
                .budget
                .spent_tokens,
            4
        );

        let mut jump = draft(&task_b, &attempt, RecordKind::Transition, Phase::Running, "jump");
        jump.role = Role::Explore;
        assert!(matches!(
            store.append(&session, jump),
            Err(Error::InvalidTransition {
                from: Phase::Queued,
                to: Phase::Running
            })
        ));
        assert_eq!(
            store.get(&session, updated.record.seq).unwrap().unwrap().phase,
            Phase::Queued
        );
    }

    fn wide(session: &SessionId) -> Query {
        let mut query = Query::new(session.clone());
        query.limit = 100;
        query
    }

    fn seq_list(page: &Page) -> Vec<u64> {
        page.records.iter().map(|record| record.seq.get()).collect()
    }

    fn draft(task: &TaskId, attempt: &AttemptId, kind: RecordKind, phase: Phase, key: &str) -> Draft {
        Draft {
            event_key: EventKey::new(key).unwrap(),
            task_id: task.clone(),
            attempt_id: attempt.clone(),
            recorded_at_ms: 1_700_000_000_000,
            kind,
            phase,
            role: Role::Implement,
            title: "Parse ops".into(),
            model: None,
            provider: None,
            sandbox: Sandbox::Off,
            branch: None,
            checks: Checks::None,
            budget: Budget::default(),
            transcript_ref: None,
            diff_ref: None,
            reason: None,
        }
    }
}
