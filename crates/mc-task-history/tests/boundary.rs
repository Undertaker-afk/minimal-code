//! The storage boundary is the [`HistoryStore`] trait, not the memory map.

use mc_task_history::*;

/// Forwards every call so the contract cannot touch [`MemoryHistory`] fields.
struct Boundary(MemoryHistory);

impl HistoryStore for Boundary {
    fn append(&mut self, session: &SessionId, draft: Draft) -> Result<Appended> {
        self.0.append(session, draft)
    }

    fn query(&self, query: &Query) -> Result<Page> {
        self.0.query(query)
    }

    fn tasks(&self, query: &TaskQuery) -> Result<Page> {
        self.0.tasks(query)
    }

    fn get(&self, session: &SessionId, seq: Seq) -> Result<Option<HistoryRecord>> {
        self.0.get(session, seq)
    }
}

#[test]
fn storage_boundary_honors_the_query_contract() {
    contract::check(&mut Boundary(MemoryHistory::new()));
}

#[test]
fn capacity_accepts_the_boundary_and_rejects_the_next_row() {
    let mut store = MemoryHistory::with_capacity(2);
    let session = SessionId::new("s").unwrap();
    let task = TaskId::new("t").unwrap();
    let attempt = AttemptId::new("a").unwrap();
    let first = row(&task, &attempt, Phase::Queued, "one");
    store.append(&session, first.clone()).unwrap();
    let mut second = first.clone();
    second.event_key = EventKey::new("two").unwrap();
    second.phase = Phase::Starting;
    store.append(&session, second).unwrap();

    let mut third = first.clone();
    third.event_key = EventKey::new("three").unwrap();
    third.phase = Phase::Running;
    assert!(matches!(store.append(&session, third), Err(Error::Capacity { max: 2 })));

    let replay = store.append(&session, first).unwrap();
    assert!(replay.duplicate);
    assert_eq!(replay.record.seq.get(), 1);

    let mut query = Query::new(session);
    query.limit = 100;
    let page = store.query(&query).unwrap();
    assert_eq!(page.records.len(), 2);
    assert_eq!(page.applied_limit, 100);
    assert!(page.next_seq.is_none());
}

#[test]
fn spellings_match_the_history_records_checks() {
    assert_eq!(SCHEMA_OWNER, "history");
    assert_eq!(TABLE, "history_records");
    assert_eq!(QUERY_CONTRACT_VERSION, 1);
    assert_eq!(
        columns::ALL,
        [
            "session_id",
            "seq",
            "event_key",
            "task_id",
            "attempt_id",
            "recorded_at_ms",
            "kind",
            "phase",
            "role",
            "title",
            "model",
            "provider",
            "sandbox",
            "branch",
            "checks",
            "reserved_tokens",
            "spent_tokens",
            "reserved_usd_micros",
            "spent_usd_micros",
            "transcript_ref",
            "diff_ref",
            "reason",
        ]
    );
    assert_eq!(
        RecordKind::ALL.map(RecordKind::as_str),
        ["transition", "usage", "annotation"]
    );
    assert_eq!(
        Phase::ALL.map(Phase::as_str),
        [
            "queued",
            "starting",
            "running",
            "waiting_input",
            "waiting_approval",
            "cancelling",
            "succeeded",
            "failed",
            "cancelled",
            "interrupted",
        ]
    );
    assert_eq!(Role::ALL.map(Role::as_str), ["explore", "review", "implement"]);
    assert_eq!(
        Sandbox::ALL.map(Sandbox::as_str),
        ["off", "pending", "enforced", "unavailable"]
    );
    assert_eq!(Checks::ALL.map(Checks::as_str), ["none", "pending", "passed", "failed"]);
    for kind in RecordKind::ALL {
        assert_eq!(RecordKind::parse(kind.as_str()), Some(kind));
    }
    for phase in Phase::ALL {
        assert_eq!(Phase::parse(phase.as_str()), Some(phase));
    }
    assert!(!can_follow(Phase::WaitingApproval, Phase::Succeeded));
    assert!(can_follow(Phase::Running, Phase::WaitingApproval));
    assert!(can_follow(Phase::WaitingApproval, Phase::Running));
}

fn row(task: &TaskId, attempt: &AttemptId, phase: Phase, key: &str) -> Draft {
    Draft {
        event_key: EventKey::new(key).unwrap(),
        task_id: task.clone(),
        attempt_id: attempt.clone(),
        recorded_at_ms: 10,
        kind: RecordKind::Transition,
        phase,
        role: Role::Implement,
        title: "Parse ops".into(),
        model: None,
        provider: None,
        sandbox: Sandbox::Off,
        branch: None,
        checks: Checks::None,
        budget: Budget {
            reserved_tokens: 1,
            spent_tokens: 0,
            reserved_usd_micros: 0,
            spent_usd_micros: 0,
        },
        transcript_ref: None,
        diff_ref: None,
        reason: None,
    }
}
