//! A snapshot saved after `delete` must not bring the chat back (frontend request 7).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::StopReason;
use mc_runtime::{
    ChatListQuery, ChatStoreError, HostConfig, Mode, ModelRegistry, NewChat, RunRecord, RunState, SNAPSHOT_VERSION,
    Session, SessionEvent, SessionOptions, SessionSnapshot, SessionSnapshotStore, SqliteChatStore, TranscriptRecord,
    Usage,
};
use tokio::runtime::Runtime;

fn snapshot(id: &str, revision: u64) -> SessionSnapshot {
    SessionSnapshot {
        version: SNAPSHOT_VERSION,
        session_id: id.into(),
        revision,
        workspace: PathBuf::from("."),
        model: "mock".into(),
        mode: Mode::Build,
        turns: 1,
        usage: Usage::default(),
        usd: 0.0,
        last_run: 1,
        runs: vec![RunRecord {
            run: 1,
            prompt: "do it".into(),
            state: RunState::Finished,
            detail: None,
            finish: None,
        }],
        transcript: vec![TranscriptRecord {
            seq: 0,
            run: 1,
            turn: 1,
            entry: mc_runtime::Entry::User("do it".into()),
        }],
        queue: Vec::new(),
        queue_held: false,
        next_queue_id: 1,
        last_finish: None,
        checklist: Default::default(),
        changes: Vec::new(),
        pending_prompts: Vec::new(),
        goal: None,
        tasks: Vec::new(),
    }
}

fn chat_count(store: &SqliteChatStore) -> usize {
    let query = ChatListQuery {
        archived: mc_runtime::ArchiveFilter::All,
        ..Default::default()
    };
    store.list(&query).unwrap().chats.len()
}

#[test]
fn a_save_after_delete_does_not_recreate_the_chat() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    store.save_snapshot(&snapshot("gone", 1)).unwrap();
    assert!(store.delete("gone").unwrap());
    assert_eq!(chat_count(&store), 0);

    // The late save from a session that was still shutting down.
    store
        .save_snapshot(&snapshot("gone", 2))
        .expect("a late save is ignored, not an error");
    assert!(store.get("gone").unwrap().is_none(), "the chat stays deleted");
    assert!(store.load_snapshot("gone").unwrap().is_none());
    assert_eq!(chat_count(&store), 0);
    assert!(
        store
            .transcript("gone", None, None, None, 10)
            .map_or(true, |page| page.records.is_empty()),
        "no transcript rows came back either"
    );
}

#[test]
fn delete_before_the_first_save_also_sticks_and_is_idempotent() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    assert!(!store.delete("early").unwrap(), "nothing to delete yet");
    store.save_snapshot(&snapshot("early", 1)).unwrap();
    assert!(store.get("early").unwrap().is_none());
    assert!(!store.delete("early").unwrap());
    assert!(!store.delete("early").unwrap(), "deleting twice is fine");
}

#[test]
fn a_deleted_id_is_refused_by_create_and_other_chats_are_unaffected() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    store.create(NewChat::new("a", "A", "mock")).unwrap();
    store.delete("a").unwrap();
    let error = store.create(NewChat::new("a", "A again", "mock")).unwrap_err();
    assert!(matches!(error, ChatStoreError::Deleted(id) if id == "a"));
    store.save_snapshot(&snapshot("other", 1)).unwrap();
    assert!(store.get("other").unwrap().is_some());
}

#[test]
fn tombstones_survive_reopening_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("minimal.db");
    {
        let store = SqliteChatStore::open(&path).unwrap();
        store.save_snapshot(&snapshot("gone", 1)).unwrap();
        store.delete("gone").unwrap();
    }
    let store = SqliteChatStore::open(&path).unwrap();
    store.save_snapshot(&snapshot("gone", 5)).unwrap();
    assert!(store.get("gone").unwrap().is_none());
}

fn session_for(
    store: Arc<SqliteChatStore>,
    rt: &Runtime,
    dir: &std::path::Path,
) -> (Session, mc_runtime::SessionEvents) {
    let provider = ScriptedProvider::new(vec![Script::new().text("done").stop(StopReason::EndTurn).build()]);
    let mut config = HostConfig::new(
        dir,
        ModelRegistry::from_toml_str("[models.mock]\nprovider = \"prov\"\n").unwrap(),
        "mock",
    );
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    let options = SessionOptions {
        id: Some("live".into()),
        store: Some(store),
        title_generator: None,
    };
    rt.block_on(Session::open_with(config, rt.handle().clone(), options))
        .unwrap()
}

#[test]
fn delete_then_shutdown_and_shutdown_then_delete_both_leave_the_chat_deleted() {
    for delete_first in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let rt = Runtime::new().unwrap();
        let chats = Arc::new(SqliteChatStore::open_in_memory().unwrap());
        let (session, mut events) = session_for(chats.clone(), &rt, dir.path());
        session.prompt("hi").unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut finished = false;
        while !finished {
            assert!(Instant::now() < deadline, "timed out");
            finished = events.drain().iter().any(|event| {
                matches!(
                    event,
                    SessionEvent::RunState {
                        state: RunState::Finished,
                        ..
                    }
                )
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        if delete_first {
            chats.delete("live").unwrap();
            rt.block_on(session.shutdown());
        } else {
            rt.block_on(session.shutdown());
            assert!(chats.delete("live").unwrap());
        }
        let failures: Vec<_> = events
            .drain()
            .into_iter()
            .filter(|event| matches!(event, SessionEvent::SnapshotFailed { .. }))
            .collect();
        assert!(
            failures.is_empty(),
            "a deleted chat is not a snapshot failure: {failures:?}"
        );
        assert!(chats.get("live").unwrap().is_none(), "delete_first = {delete_first}");
    }
}
