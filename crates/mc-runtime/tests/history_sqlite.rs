//! Contract and restart-recovery tests for [`SqliteHistoryStore`].

use mc_db::rusqlite::{Connection, TransactionBehavior};
use mc_runtime::SqliteHistoryStore;
use mc_task_history::{
    AttemptId, Budget, Checks, Draft, Error, EventKey, HistoryStore, Order, Phase, Query, RecordKind, Role, Sandbox,
    Seq, SessionId, TaskId, TaskQuery, contract, open_reserved_tokens,
};
use tempfile::TempDir;

fn db_path(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("state").join("minimal.db")
}

fn draft(task: &str, attempt: &str, kind: RecordKind, phase: Phase, key: &str, ts: u64) -> Draft {
    Draft {
        event_key: EventKey::new(key).unwrap(),
        task_id: TaskId::new(task).unwrap(),
        attempt_id: AttemptId::new(attempt).unwrap(),
        recorded_at_ms: ts,
        kind,
        phase,
        role: Role::Implement,
        title: "Implement persistence".into(),
        model: Some("claude-sonnet".into()),
        provider: Some("anthropic".into()),
        sandbox: Sandbox::Enforced,
        branch: Some("t3/chat-sqlite-store".into()),
        checks: Checks::Pending,
        budget: Budget {
            reserved_tokens: 100,
            spent_tokens: 20,
            reserved_usd_micros: 500,
            spent_usd_micros: 100,
        },
        transcript_ref: Some("ref-t1".into()),
        diff_ref: Some("ref-d1".into()),
        reason: None,
    }
}

#[test]
fn in_memory_sqlite_history_honors_contract() {
    let mut store = SqliteHistoryStore::open_in_memory().unwrap();
    contract::check(&mut store);
}

#[test]
fn file_backed_sqlite_history_honors_contract() {
    let dir = TempDir::new().unwrap();
    let mut store = SqliteHistoryStore::open(db_path(&dir)).unwrap();
    contract::check(&mut store);
}

#[test]
fn sqlite_history_capacity_matches_memory_store() {
    let mut store = SqliteHistoryStore::open_in_memory().unwrap().with_capacity(2);
    let session = SessionId::new("s-cap").unwrap();
    let first = draft("t1", "a1", RecordKind::Transition, Phase::Queued, "k1", 10);
    store.append(&session, first.clone()).unwrap();

    let mut second = first.clone();
    second.event_key = EventKey::new("k2").unwrap();
    second.phase = Phase::Starting;
    store.append(&session, second).unwrap();

    let mut third = first.clone();
    third.event_key = EventKey::new("k3").unwrap();
    third.phase = Phase::Running;
    assert!(matches!(store.append(&session, third), Err(Error::Capacity { max: 2 })));

    // Replaying an existing key does not fail on capacity and returns the stored row.
    let replay = store.append(&session, first).unwrap();
    assert!(replay.duplicate);
    assert_eq!(replay.record.seq.get(), 1);
}

#[test]
fn restart_recovery_preserves_rows_sequences_and_idempotency() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s1 = SessionId::new("sess-1").unwrap();
    let s2 = SessionId::new("sess-2").unwrap();

    let mut d1 = draft("task-1", "att-1", RecordKind::Transition, Phase::Queued, "e1", 1);
    d1.budget.spent_tokens = 0;
    let mut d2 = draft("task-1", "att-1", RecordKind::Transition, Phase::Starting, "e2", 2);
    d2.budget.spent_tokens = 10;
    let mut d3 = draft("task-2", "att-1", RecordKind::Transition, Phase::Queued, "e3", 3);
    d3.role = Role::Review;
    d3.budget.reserved_tokens = 50;
    d3.budget.spent_tokens = 0;

    {
        let mut store = SqliteHistoryStore::open(&path).unwrap();
        assert_eq!(store.append(&s1, d1.clone()).unwrap().record.seq.get(), 1);
        assert_eq!(store.append(&s1, d2.clone()).unwrap().record.seq.get(), 2);
        assert_eq!(store.append(&s2, d3.clone()).unwrap().record.seq.get(), 1);
        // Drop store without explicit close to simulate process exit with WAL active.
    }

    let mut reopened = SqliteHistoryStore::open(&path).unwrap();
    let q1 = reopened.query(&Query::new(s1.clone())).unwrap();
    assert_eq!(q1.records.len(), 2);
    assert_eq!(q1.records[0].seq.get(), 1);
    assert_eq!(q1.records[1].seq.get(), 2);

    // Replay of e1 after restart returns duplicate without advancing seq.
    let replay = reopened.append(&s1, d1.clone()).unwrap();
    assert!(replay.duplicate);
    assert_eq!(replay.record.seq.get(), 1);

    // Mismatched payload on e1 after restart returns IdempotencyConflict.
    let mut conflict = d1;
    conflict.title = "Different".into();
    assert!(matches!(
        reopened.append(&s1, conflict),
        Err(Error::IdempotencyConflict)
    ));

    // Next append continues at seq 3 and obeys state transition rules from persisted seq 2.
    let d4 = draft("task-1", "att-1", RecordKind::Transition, Phase::Running, "e4", 4);
    let appended = reopened.append(&s1, d4).unwrap();
    assert!(!appended.duplicate);
    assert_eq!(appended.record.seq.get(), 3);

    // Invalid transition against persisted state is still rejected after restart.
    let bad = draft("task-1", "att-1", RecordKind::Transition, Phase::Queued, "e5", 5);
    assert!(matches!(
        reopened.append(&s1, bad),
        Err(Error::InvalidTransition {
            from: Phase::Running,
            to: Phase::Queued
        })
    ));

    // Task view and open_reserved_tokens match across restart.
    let tasks_s1 = reopened.tasks(&TaskQuery::new(s1)).unwrap();
    assert_eq!(tasks_s1.records.len(), 1);
    assert_eq!(tasks_s1.records[0].phase, Phase::Running);
    assert_eq!(open_reserved_tokens(&tasks_s1.records), 80);

    let tasks_s2 = reopened.tasks(&TaskQuery::new(s2)).unwrap();
    assert_eq!(tasks_s2.records.len(), 1);
    assert_eq!(tasks_s2.records[0].role, Role::Review);
}

#[test]
fn dropped_mid_sequence_transaction_rolls_back_cleanly_on_reopen() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s1 = SessionId::new("sess-crash").unwrap();

    {
        let mut store = SqliteHistoryStore::open(&path).unwrap();
        let d1 = draft("t1", "a1", RecordKind::Transition, Phase::Queued, "k1", 10);
        assert_eq!(store.append(&s1, d1).unwrap().record.seq.get(), 1);
    }

    // Simulate a crash mid-sequence by opening a raw connection, starting an immediate write
    // transaction that advances history_seq and inserts a row, and dropping it without commit.
    {
        let mut raw = Connection::open(&path).unwrap();
        let tx = raw.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        let seq = mc_db::history::next_seq(&tx, s1.as_str()).unwrap();
        assert_eq!(seq, 2);
        tx.execute(
            "INSERT INTO history_records (
                session_id, seq, event_key, task_id, attempt_id, recorded_at_ms,
                kind, phase, role, title, sandbox, checks,
                reserved_tokens, spent_tokens, reserved_usd_micros, spent_usd_micros
            ) VALUES (?1, ?2, 'k-uncommitted', 't1', 'a1', 20, 'transition', 'starting', 'implement', 'Crash', 'off', 'none', 0, 0, 0, 0)",
            mc_db::rusqlite::params![s1.as_str(), seq],
        )
        .unwrap();
        // Drop `tx` without calling `commit()`, then drop `raw`.
    }

    let mut reopened = SqliteHistoryStore::open(&path).unwrap();
    assert!(reopened.get(&s1, Seq::from_raw(2).unwrap()).unwrap().is_none());

    let mut q = Query::new(s1.clone());
    q.order = Order::SeqAsc;
    let page = reopened.query(&q).unwrap();
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.records[0].seq.get(), 1);

    // Sequence 2 was not burned by the aborted transaction.
    let d2 = draft("t1", "a1", RecordKind::Transition, Phase::Starting, "k2", 25);
    let next = reopened.append(&s1, d2).unwrap();
    assert_eq!(next.record.seq.get(), 2);
}

#[test]
fn failed_append_inside_sequence_does_not_burn_seq_across_restart() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s1 = SessionId::new("sess-seq").unwrap();

    {
        let mut store = SqliteHistoryStore::open(&path).unwrap();
        let d1 = draft("t1", "a1", RecordKind::Transition, Phase::Queued, "k1", 10);
        assert_eq!(store.append(&s1, d1).unwrap().record.seq.get(), 1);

        // Invalid transition fails before allocating a seq.
        let bad = draft("t1", "a1", RecordKind::Transition, Phase::Running, "k-bad", 11);
        assert!(matches!(
            store.append(&s1, bad),
            Err(Error::InvalidTransition {
                from: Phase::Queued,
                to: Phase::Running
            })
        ));
    }

    let mut reopened = SqliteHistoryStore::open(&path).unwrap();
    let d2 = draft("t1", "a1", RecordKind::Transition, Phase::Starting, "k2", 12);
    assert_eq!(reopened.append(&s1, d2).unwrap().record.seq.get(), 2);

    // Ensure Database::open fails cleanly on foreign sqlite file too.
    let foreign = dir.path().join("foreign.db");
    Connection::open(&foreign)
        .unwrap()
        .execute_batch("CREATE TABLE other (x INTEGER);")
        .unwrap();
    assert!(SqliteHistoryStore::open(&foreign).is_err());
}
