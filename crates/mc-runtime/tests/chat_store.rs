//! Persistence, query, cascade-delete, migration, and restart-recovery tests for [`SqliteChatStore`].

use std::path::PathBuf;

use mc_agent::{AssistantBlock, CallRecord, CallResult, Entry};
use mc_db::{
    Database, DbError, Migration, SchemaModule,
    rusqlite::{Connection, TransactionBehavior},
};
use mc_llm::OpaqueBlock;
use mc_runtime::{
    ArchiveFilter, CHATS_MODULE, CHATS_SCHEMA_OWNER, ChatListQuery, ChatStoreError, ChecklistItemSnapshot,
    ChecklistItemStatus, ChecklistSnapshot, Mode, NewChat, QueuedPrompt, RunRecord, RunState, SNAPSHOT_VERSION,
    SessionSnapshot, SessionSnapshotStore, SnapshotError, SqliteChatStore, SqliteHistoryStore, TranscriptRecord,
    WorkspaceFilter, open_minimal_db,
};
use mc_task_history::{
    AttemptId, Budget, Checks, Draft, EventKey, HistoryStore, Phase, Query, RecordKind, Role, Sandbox, SessionId,
    TaskId,
};
use mc_tokens::Usage;
use serde_json::json;
use tempfile::TempDir;

fn db_path(dir: &TempDir) -> PathBuf {
    dir.path().join("state").join("minimal.db")
}

#[test]
fn chat_crud_rename_archive_and_cascade_delete() {
    let store = SqliteChatStore::open_in_memory().unwrap();

    // Validation rejects empty/control inputs with typed errors.
    assert!(matches!(
        store.create(NewChat::new("   ", "Title", "mock-a")),
        Err(ChatStoreError::InvalidField { field: "chat_id", .. })
    ));
    assert!(matches!(
        store.create(NewChat::new("c1", "   ", "mock-a")),
        Err(ChatStoreError::InvalidField { field: "title", .. })
    ));
    assert!(matches!(
        store.create(NewChat::new("c1", "Bad\0Title", "mock-a")),
        Err(ChatStoreError::InvalidField { field: "title", .. })
    ));

    let mut c1 = NewChat::new("chat-1", "  Initial chat  ", "mock-a");
    c1.workspace = Some(PathBuf::from("/repo/alpha"));
    c1.mode = Mode::Plan;
    c1.created_at_ms = Some(1_000);
    let created = store.create(c1).unwrap();
    assert_eq!(created.chat_id, "chat-1");
    assert_eq!(created.title, "Initial chat");
    assert_eq!(created.workspace, Some(PathBuf::from("/repo/alpha")));
    assert_eq!(created.mode, Mode::Plan);
    assert!(!created.archived);
    assert_eq!(created.created_at_ms, 1_000);
    assert_eq!(created.updated_at_ms, 1_000);

    // Duplicate id rejected.
    assert!(matches!(
        store.create(NewChat::new("chat-1", "Dup", "mock-a")),
        Err(ChatStoreError::AlreadyExists(ref id)) if id == "chat-1"
    ));

    // Append transcript entries keyed by chat/run/turn.
    let r0 = store
        .append_transcript_raw("chat-1", 1, 1, "user", r#"{"User":"hello"}"#, Some(1_100))
        .unwrap();
    assert_eq!((r0.seq, r0.run_id, r0.turn), (0, 1, 1));

    let r1 = store
        .append_transcript_raw(
            "chat-1",
            1,
            1,
            "assistant",
            r#"{"Assistant":[{"Text":"hi"}]}"#,
            Some(1_200),
        )
        .unwrap();
    assert_eq!((r1.seq, r1.run_id, r1.turn), (1, 1, 1));

    let r2 = store
        .append_transcript_raw("chat-1", 2, 2, "user", r#"{"User":"next"}"#, Some(1_300))
        .unwrap();
    assert_eq!((r2.seq, r2.run_id, r2.turn), (2, 2, 2));

    // Filter transcript by run_id and turn, plus paging.
    let all = store.transcript_rows("chat-1", None, None, None, 2).unwrap();
    assert_eq!(all.rows.len(), 2);
    assert_eq!(all.next_seq, Some(1));
    let rest = store.transcript_rows("chat-1", None, None, all.next_seq, 2).unwrap();
    assert_eq!(rest.rows.len(), 1);
    assert_eq!(rest.rows[0].seq, 2);
    assert_eq!(rest.next_seq, None);

    let run2 = store.transcript_rows("chat-1", Some(2), Some(2), None, 50).unwrap();
    assert_eq!(run2.rows.len(), 1);
    assert_eq!(run2.rows[0].payload_json, r#"{"User":"next"}"#);

    // Rename & archive & model switch.
    let renamed = store.rename("chat-1", "  Renamed chat  ").unwrap();
    assert_eq!(renamed.title, "Renamed chat");
    assert!(renamed.updated_at_ms >= 1_300);

    let archived = store.set_archived("chat-1", true).unwrap();
    assert!(archived.archived);

    let switched = store.set_model("chat-1", "mock-b").unwrap();
    assert_eq!(switched.model, "mock-b");

    // Rename/delete missing chat.
    assert!(matches!(
        store.rename("missing", "Title"),
        Err(ChatStoreError::NotFound(_))
    ));
    assert!(!store.delete("missing").unwrap());

    // Transcript table is append-only (UPDATE is aborted by trigger).
    {
        let db = store.database().lock().unwrap();
        let err = db
            .connection()
            .execute(
                "UPDATE chats_transcript SET payload_json = '{}' WHERE chat_id = 'chat-1'",
                [],
            )
            .unwrap_err();
        assert!(err.to_string().contains("append-only"), "{err}");
    }

    // Delete cascades to chats_transcript.
    assert!(store.delete("chat-1").unwrap());
    assert!(store.get("chat-1").unwrap().is_none());
    let after_delete = store.transcript_rows("chat-1", None, None, None, 50).unwrap();
    assert!(after_delete.rows.is_empty());

    let orphan_count: i64 = store
        .database()
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT count(*) FROM chats_transcript WHERE chat_id = 'chat-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphan_count, 0);
}

#[test]
fn list_filters_by_workspace_archive_recency_and_pages_deterministically() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    let ws_a = PathBuf::from("/ws/a");
    let ws_b = PathBuf::from("/ws/b");

    let items = [
        ("c1", Some(&ws_a), 100_u64, false),
        ("c2", Some(&ws_a), 300, false),
        ("c3", Some(&ws_a), 300, false), // ties with c2 on updated_at_ms -> ordered c3 before c2
        ("c4", Some(&ws_a), 500, true),  // archived
        ("c5", Some(&ws_b), 400, false),
        ("c6", None, 200, false),
    ];
    for (id, ws, ts, archived) in items {
        let mut nc = NewChat::new(id, format!("Title {id}"), "mock-a");
        nc.workspace = ws.cloned();
        nc.created_at_ms = Some(ts);
        store.create(nc).unwrap();
        if archived {
            store.set_archived(id, true).unwrap();
            store.touch_updated_at(id, ts).unwrap();
        }
    }

    // Active chats in ws_a, page size 2.
    let q1 = ChatListQuery {
        workspace: WorkspaceFilter::Exact(ws_a.clone()),
        archived: ArchiveFilter::ActiveOnly,
        after: None,
        limit: 2,
    };
    let p1 = store.list(&q1).unwrap();
    let ids1: Vec<&str> = p1.chats.iter().map(|c| c.chat_id.as_str()).collect();
    assert_eq!(ids1, ["c3", "c2"]);
    assert!(p1.next_cursor.is_some());

    let p2 = store
        .list(&ChatListQuery {
            after: p1.next_cursor,
            ..q1
        })
        .unwrap();
    let ids2: Vec<&str> = p2.chats.iter().map(|c| c.chat_id.as_str()).collect();
    assert_eq!(ids2, ["c1"]);
    assert_eq!(p2.next_cursor, None);

    // Archived only in ws_a.
    let arch = store
        .list(&ChatListQuery {
            workspace: WorkspaceFilter::Exact(ws_a),
            archived: ArchiveFilter::ArchivedOnly,
            after: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(
        arch.chats.iter().map(|c| c.chat_id.as_str()).collect::<Vec<_>>(),
        ["c4"]
    );

    // Unfiled only.
    let unfiled = store
        .list(&ChatListQuery {
            workspace: WorkspaceFilter::Unfiled,
            archived: ArchiveFilter::All,
            after: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(
        unfiled.chats.iter().map(|c| c.chat_id.as_str()).collect::<Vec<_>>(),
        ["c6"]
    );

    // Page limit validation.
    assert!(matches!(
        store.list(&ChatListQuery {
            limit: 0,
            ..Default::default()
        }),
        Err(ChatStoreError::PageLimit { max: 100, got: 0 })
    ));
    assert!(matches!(
        store.list(&ChatListQuery {
            limit: 101,
            ..Default::default()
        }),
        Err(ChatStoreError::PageLimit { max: 100, got: 101 })
    ));
}

#[test]
fn restart_recovery_and_mid_sequence_abort_preserve_chats_and_history_together() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    {
        let db = open_minimal_db(&path).unwrap();
        let chats = SqliteChatStore::from_database(db.clone());
        let mut history = SqliteHistoryStore::from_database(db);

        let mut nc = NewChat::new("c-persist", "Keep me", "mock-a");
        nc.workspace = Some(PathBuf::from("/proj"));
        nc.created_at_ms = Some(5_000);
        chats.create(nc).unwrap();
        chats
            .append_transcript_raw("c-persist", 1, 1, "user", r#"{"User":"hi"}"#, Some(5_100))
            .unwrap();

        let sess = SessionId::new("c-persist").unwrap();
        let d = Draft {
            event_key: EventKey::new("k1").unwrap(),
            task_id: TaskId::new("t1").unwrap(),
            attempt_id: AttemptId::new("a1").unwrap(),
            recorded_at_ms: 5_200,
            kind: RecordKind::Transition,
            phase: Phase::Queued,
            role: Role::Implement,
            title: "Task one".into(),
            model: None,
            provider: None,
            sandbox: Sandbox::Off,
            branch: None,
            checks: Checks::None,
            budget: Budget::default(),
            transcript_ref: None,
            diff_ref: None,
            reason: None,
        };
        assert_eq!(history.append(&sess, d).unwrap().record.seq.get(), 1);
    }

    // Drop a raw uncommitted transaction mid-sequence on minimal.db (both tables).
    {
        let mut raw = Connection::open(&path).unwrap();
        raw.pragma_update(None, "foreign_keys", true).unwrap();
        let tx = raw.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        tx.execute(
            "INSERT INTO chats_transcript (chat_id, seq, run_id, turn, entry_kind, payload_json, created_at_ms)
             VALUES ('c-persist', 1, 1, 1, 'assistant', '{\"Assistant\":[]}', 5300)",
            [],
        )
        .unwrap();
        tx.execute("UPDATE chats SET title = 'Uncommitted' WHERE chat_id = 'c-persist'", [])
            .unwrap();
        // Drop without commit.
    }

    // Reopen both stores on the same minimal.db.
    let db = open_minimal_db(&path).unwrap();
    let chats = SqliteChatStore::from_database(db.clone());
    let history = SqliteHistoryStore::from_database(db);

    let chat = chats.get("c-persist").unwrap().expect("chat survives restart");
    assert_eq!(chat.title, "Keep me");
    let rows = chats.transcript_rows("c-persist", None, None, None, 50).unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0].seq, 0);

    // Next append uses seq 1 cleanly.
    let next = chats
        .append_transcript_raw(
            "c-persist",
            1,
            1,
            "assistant",
            r#"{"Assistant":[{"Text":"ok"}]}"#,
            Some(5_400),
        )
        .unwrap();
    assert_eq!(next.seq, 1);

    let hpage = history
        .query(&Query::new(SessionId::new("c-persist").unwrap()))
        .unwrap();
    assert_eq!(hpage.records.len(), 1);
    assert_eq!(hpage.records[0].title, "Task one");
}

#[test]
fn chats_schema_versioning_and_incremental_owner_migration() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);

    // Open with history only first, then reopen adding chats module.
    drop(SqliteHistoryStore::open(&path).unwrap());
    let db = open_minimal_db(&path).unwrap();
    let ledger = db.lock().unwrap().applied_migrations().unwrap();
    assert!(ledger.iter().any(|m| m.owner == "history" && m.version == 1));
    assert!(ledger.iter().any(|m| m.owner == CHATS_SCHEMA_OWNER && m.version == 1));
    assert!(ledger.iter().any(|m| m.owner == CHATS_SCHEMA_OWNER && m.version == 2));
    assert!(ledger.iter().any(|m| m.owner == CHATS_SCHEMA_OWNER && m.version == 3));
    drop(db);

    // Simulate a newer chats schema written by a newer binary -> older binary must refuse.
    let latest = CHATS_MODULE.latest_version();
    let mut future_migrations = CHATS_MODULE.migrations.to_vec();
    future_migrations.push(Migration {
        version: latest + 1,
        name: "add_pinned",
        sql: "ALTER TABLE chats ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;",
    });
    let future_migrations: &'static [Migration] = Box::leak(future_migrations.into_boxed_slice());
    let future_mod = SchemaModule::new(CHATS_SCHEMA_OWNER, future_migrations);
    drop(Database::open(&path, &[future_mod]).unwrap());

    let err = SqliteChatStore::open(&path).unwrap_err();
    assert!(
        matches!(
            err,
            ChatStoreError::Db(DbError::SchemaTooNew {
                ref owner,
                found,
                supported
            }) if owner == CHATS_SCHEMA_OWNER && found == latest + 1 && supported == latest
        ),
        "{err:?}"
    );
}

fn sample_snapshot(session_id: &str, workspace: PathBuf) -> SessionSnapshot {
    SessionSnapshot {
        version: SNAPSHOT_VERSION,
        session_id: session_id.to_owned(),
        revision: 1,
        workspace,
        model: "mock-a".into(),
        mode: Mode::Build,
        turns: 2,
        usage: Usage {
            input: 120,
            cache_write: 40,
            cache_read: 80,
            output: 35,
            reasoning: 10,
        },
        usd: 0.0125,
        last_run: 2,
        runs: vec![
            RunRecord {
                run: 1,
                prompt: "Inspect README.md".into(),
                state: RunState::Finished,
                detail: None,
                finish: None,
            },
            RunRecord {
                run: 2,
                prompt: "Fix bug".into(),
                state: RunState::Running,
                detail: None,
                finish: None,
            },
        ],
        transcript: vec![
            TranscriptRecord {
                seq: 0,
                run: 1,
                turn: 1,
                entry: Entry::User("Inspect README.md".into()),
            },
            TranscriptRecord {
                seq: 1,
                run: 1,
                turn: 1,
                entry: Entry::Assistant(vec![
                    AssistantBlock::Thinking(OpaqueBlock {
                        value: json!({"sig": "abc"}),
                    }),
                    AssistantBlock::Text("Reading file".into()),
                    AssistantBlock::Call(CallRecord {
                        id: "c1".into(),
                        name: "read".into(),
                        args: json!({"path": "README.md"}),
                    }),
                ]),
            },
            TranscriptRecord {
                seq: 2,
                run: 1,
                turn: 2,
                entry: Entry::ToolResults {
                    results: vec![CallResult {
                        id: "c1".into(),
                        text: "hello".into(),
                        is_error: false,
                    }],
                    notes: vec!["stay concise".into()],
                },
            },
            TranscriptRecord {
                seq: 3,
                run: 2,
                turn: 2,
                entry: Entry::System("budget warning".into()),
            },
        ],
        queue: vec![QueuedPrompt {
            id: 1,
            text: "Follow up".into(),
            inputs: Vec::new(),
        }],
        queue_held: true,
        next_queue_id: 2,
        last_finish: None,
        checklist: mc_runtime::ChecklistSnapshot::default(),
        pending_prompts: Vec::new(),
        changes: Vec::new(),
        goal: None,
        tasks: Vec::new(),
    }
}

#[test]
fn snapshot_store_roundtrip_reopen_revision_and_restart_recovery() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let ws = PathBuf::from("/repo/workspace");
    let mut snap = sample_snapshot("sess-snap", ws.clone());

    {
        let store = SqliteChatStore::open(&path).unwrap();
        assert_eq!(store.load_snapshot("missing").unwrap(), None);
        assert_eq!(store.load_snapshot("").unwrap(), None);

        // Save snapshot without pre-creating chat -> auto-creates metadata row with derived title.
        store.save_snapshot(&snap).unwrap();
        let loaded = store.load_snapshot("sess-snap").unwrap().unwrap();
        assert_eq!(loaded, snap);
        assert_eq!(loaded.validate(), Ok(()));

        // User renames and archives the chat; subsequent snapshot save preserves title and archived flag.
        store.rename("sess-snap", "Custom Title").unwrap();
        store.set_archived("sess-snap", true).unwrap();

        // Stale or equal revision is ignored without touching stored state.
        let mut stale = snap.clone();
        stale.model = "stale-model".into();
        store.save_snapshot(&stale).unwrap();
        assert_eq!(store.load_snapshot("sess-snap").unwrap().unwrap().model, "mock-a");

        // Advance revision and append new transcript entry incrementally.
        snap.revision = 2;
        snap.model = "mock-b".into();
        snap.mode = Mode::Plan;
        snap.turns = 3;
        snap.runs[1].state = RunState::Failed;
        snap.runs[1].detail = Some("interrupted".into());
        snap.transcript.push(TranscriptRecord {
            seq: 4,
            run: 2,
            turn: 3,
            entry: Entry::User("retry".into()),
        });
        store.save_snapshot(&snap).unwrap();
    }

    // Reopen database after simulated restart.
    let reopened_store = SqliteChatStore::open(&path).unwrap();
    let reopened = reopened_store.reopen("sess-snap").unwrap().unwrap();
    assert_eq!(reopened.chat.title, "Custom Title");
    assert!(reopened.chat.archived);
    assert_eq!(reopened.chat.model, "mock-b");
    assert_eq!(reopened.chat.mode, Mode::Plan);
    assert_eq!(reopened.snapshot, snap);
    assert_eq!(reopened.snapshot.validate(), Ok(()));

    // Typed transcript paging works after restart.
    let page = reopened_store.transcript("sess-snap", Some(1), None, None, 2).unwrap();
    assert_eq!(page.records.len(), 2);
    assert_eq!(page.next_seq, Some(1));
    let page2 = reopened_store
        .transcript("sess-snap", Some(1), None, page.next_seq, 2)
        .unwrap();
    assert_eq!(page2.records.len(), 1);
    assert_eq!(page2.records[0].seq, 2);
    assert_eq!(page2.next_seq, None);

    // Typed append_entry continues sequentially.
    let appended = reopened_store
        .append_entry(
            "sess-snap",
            3,
            4,
            &Entry::Assistant(vec![AssistantBlock::Text("resumed".into())]),
            None,
        )
        .unwrap();
    assert_eq!(appended.seq, 5);
    assert_eq!(
        reopened_store
            .load_snapshot("sess-snap")
            .unwrap()
            .unwrap()
            .transcript
            .len(),
        6
    );
}

#[test]
fn snapshot_store_reports_corruption_on_invalid_json_and_shrunk_transcript() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    let mut snap = sample_snapshot("sess-bad", PathBuf::from("/w"));
    store.save_snapshot(&snap).unwrap();

    // Shrinking an append-only transcript is rejected.
    snap.revision = 2;
    snap.transcript.pop();
    assert!(matches!(store.save_snapshot(&snap), Err(SnapshotError::Corrupt(_))));

    // Corrupting runs_json is surfaced as SnapshotError::Corrupt on load.
    {
        let db = store.database().lock().unwrap();
        db.connection()
            .execute(
                "UPDATE chats SET runs_json = '{bad json' WHERE chat_id = 'sess-bad'",
                [],
            )
            .unwrap();
    }
    assert!(matches!(
        store.load_snapshot("sess-bad"),
        Err(SnapshotError::Corrupt(_))
    ));
}

fn checklist_snapshot() -> ChecklistSnapshot {
    ChecklistSnapshot {
        revision: 7,
        next_id: 3,
        items: vec![
            ChecklistItemSnapshot {
                id: 1,
                title: "write code".into(),
                status: ChecklistItemStatus::Done,
                evidence: Some("tests pass".into()),
                blocker: None,
                task_ref: None,
            },
            ChecklistItemSnapshot {
                id: 2,
                title: "ship".into(),
                status: ChecklistItemStatus::Blocked,
                evidence: None,
                blocker: Some("review".into()),
                task_ref: None,
            },
        ],
        pending_notes: vec!["user renamed row 2".into()],
    }
}

#[test]
fn checklist_roundtrips_with_its_revision_and_updates_on_later_saves() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    let mut snap = sample_snapshot("sess-cl", PathBuf::from("/w"));
    snap.checklist = checklist_snapshot();
    store.save_snapshot(&snap).unwrap();
    assert_eq!(
        store.load_snapshot("sess-cl").unwrap().unwrap().checklist,
        snap.checklist
    );

    snap.revision += 1;
    snap.checklist.revision = 8;
    snap.checklist.items.pop();
    store.save_snapshot(&snap).unwrap();
    let loaded = store.load_snapshot("sess-cl").unwrap().unwrap();
    assert_eq!(loaded.checklist, snap.checklist);
    assert_eq!(store.reopen("sess-cl").unwrap().unwrap().snapshot.checklist.revision, 8);

    // Clearing the checklist clears the stored value.
    snap.revision += 1;
    snap.checklist = ChecklistSnapshot::default();
    store.save_snapshot(&snap).unwrap();
    assert!(store.load_snapshot("sess-cl").unwrap().unwrap().checklist.is_empty());
}

#[test]
fn empty_checklist_loads_empty() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    store
        .save_snapshot(&sample_snapshot("sess-empty", PathBuf::from("/w")))
        .unwrap();
    assert!(store.load_snapshot("sess-empty").unwrap().unwrap().checklist.is_empty());
}

#[test]
fn corrupt_stored_checklist_is_a_typed_error() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    store
        .save_snapshot(&sample_snapshot("sess-badcl", PathBuf::from("/w")))
        .unwrap();
    store
        .database()
        .lock()
        .unwrap()
        .connection()
        .execute(
            "UPDATE chats SET checklist_json = '{not json' WHERE chat_id = 'sess-badcl'",
            [],
        )
        .unwrap();
    assert!(matches!(
        store.load_snapshot("sess-badcl"),
        Err(SnapshotError::Corrupt(m)) if m.contains("checklist_json")
    ));
    assert!(matches!(store.reopen("sess-badcl"), Err(ChatStoreError::Corrupt(_))));
}

#[test]
fn version_two_database_upgrades_and_keeps_its_chats() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    {
        let v2 = SchemaModule::new(CHATS_SCHEMA_OWNER, &CHATS_MODULE.migrations[..2]);
        let mut db = Database::open(&path, &[v2]).unwrap();
        db.transaction(|tx| -> Result<(), ChatStoreError> {
            tx.execute_batch(
                "INSERT INTO chats (chat_id, title, model, mode, created_at_ms, updated_at_ms)
                 VALUES ('v2chat', 'Old chat', 'm', 'build', 1, 1);",
            )?;
            Ok(())
        })
        .unwrap();
    }
    let store = SqliteChatStore::open(&path).unwrap();
    let loaded = store.load_snapshot("v2chat").unwrap().unwrap();
    assert!(loaded.checklist.is_empty());

    let mut snap = sample_snapshot("v2chat", PathBuf::from("/w"));
    snap.revision = 5;
    snap.checklist = checklist_snapshot();
    store.save_snapshot(&snap).unwrap();
    assert_eq!(
        store.load_snapshot("v2chat").unwrap().unwrap().checklist,
        snap.checklist
    );
}

#[test]
fn pending_prompts_roundtrip_and_corrupt_values_are_typed_errors() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    let mut snap = sample_snapshot("sess-pp", PathBuf::from("/w"));
    snap.pending_prompts = vec![
        mc_runtime::PendingPrompt::Question {
            run: 1,
            id: 3,
            call_id: "c1".into(),
            questions: vec![mc_runtime::Question {
                text: "Which?".into(),
                options: vec!["a".into(), "b".into()],
            }],
        },
        mc_runtime::PendingPrompt::Approval {
            run: 1,
            id: 4,
            call_id: "c2".into(),
            command: "cargo test".into(),
            reason: None,
            cwd: PathBuf::from("/w"),
        },
    ];
    store.save_snapshot(&snap).unwrap();
    assert_eq!(
        store.load_snapshot("sess-pp").unwrap().unwrap().pending_prompts,
        snap.pending_prompts
    );

    // Answered prompts disappear on the next save.
    snap.revision += 1;
    snap.pending_prompts.clear();
    store.save_snapshot(&snap).unwrap();
    assert!(
        store
            .load_snapshot("sess-pp")
            .unwrap()
            .unwrap()
            .pending_prompts
            .is_empty()
    );

    store
        .database()
        .lock()
        .unwrap()
        .connection()
        .execute(
            "UPDATE chats SET pending_prompts_json = '{bad' WHERE chat_id = 'sess-pp'",
            [],
        )
        .unwrap();
    match store.load_snapshot("sess-pp") {
        Err(SnapshotError::Corrupt(m)) => assert!(m.contains("pending_prompts_json"), "{m}"),
        other => panic!("expected a corrupt error, got {other:?}"),
    }
}
