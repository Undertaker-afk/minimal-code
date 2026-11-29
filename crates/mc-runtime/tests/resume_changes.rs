//! Pending (uncommitted) changes survive resume, so undo keeps working (frontend request 5).

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::StopReason;
use mc_runtime::{
    HostConfig, MemorySnapshotStore, ModelRegistry, ResumeError, Session, SessionEvent, SessionEvents, SessionOptions,
    SessionSnapshot, SessionSnapshotStore, SqliteChatStore, UndoFailure, UndoneAction,
};
use serde_json::json;
use tokio::runtime::Runtime;

const REGISTRY: &str = "[models.mock]\nprovider = \"prov\"\n";
const WAIT: Duration = Duration::from_secs(20);

fn config(root: &Path, scripts: Vec<Script>) -> HostConfig {
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    config
}

fn write_call(id: &str, path: &str, content: &str) -> Script {
    Script::new()
        .call(id, "write", &json!({ "path": path, "content": content }).to_string())
        .stop(StopReason::ToolUse)
}

fn wait_until(events: &mut SessionEvents, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        match events.try_recv() {
            Ok(event) => {
                let hit = pred(&event);
                seen.push(event);
                if hit {
                    return seen;
                }
            }
            Err(_) => {
                assert!(Instant::now() < deadline, "timed out; saw {seen:#?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

/// Runs one prompt that writes `a.txt` (call `w1`) and `b.txt` (call `w2`), then shuts the session down.
fn write_two_files(rt: &Runtime, root: &Path, store: Arc<dyn SessionSnapshotStore>, id: &str) -> SessionSnapshot {
    let scripts = vec![
        write_call("w1", "a.txt", "alpha\n"),
        write_call("w2", "b.txt", "beta\n"),
        Script::new().text("done").stop(StopReason::EndTurn),
    ];
    let options = SessionOptions {
        id: Some(id.into()),
        store: Some(store.clone()),
        title_generator: None,
    };
    let (session, mut events) = rt
        .block_on(Session::open_with(config(root, scripts), rt.handle().clone(), options))
        .unwrap();
    session.prompt("write two files").unwrap();
    wait_until(&mut events, |event| {
        matches!(
            event,
            SessionEvent::RunState {
                state: mc_runtime::RunState::Finished,
                ..
            }
        )
    });
    assert_eq!(session.uncommitted_changes().len(), 2);
    rt.block_on(session.shutdown());
    store.load_snapshot(id).unwrap().expect("saved snapshot")
}

fn resume(
    rt: &Runtime,
    root: &Path,
    store: Arc<dyn SessionSnapshotStore>,
    id: &str,
) -> Result<(Session, SessionEvents), ResumeError> {
    rt.block_on(Session::resume_from_store(
        config(root, Vec::new()),
        rt.handle().clone(),
        store,
        id,
    ))
}

#[test]
fn pending_changes_survive_resume_and_undo_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let store: Arc<dyn SessionSnapshotStore> = Arc::new(MemorySnapshotStore::new());
    let saved = write_two_files(&rt, dir.path(), store.clone(), "chat-a");
    assert_eq!(saved.changes.len(), 2, "the snapshot carries the change log");

    let (session, mut events) = resume(&rt, dir.path(), store, "chat-a").expect("resume");
    let seen = wait_until(&mut events, |event| {
        matches!(event, SessionEvent::ChangesUpdated { .. })
    });
    let Some(SessionEvent::ChangesUpdated { changes, call_id, .. }) = seen.last() else {
        panic!("expected ChangesUpdated, got {seen:#?}");
    };
    assert_eq!(changes.len(), 2);
    assert_eq!(call_id, "w2");
    assert!(seen.iter().any(|event| matches!(event, SessionEvent::Resumed { .. })));
    assert_eq!(session.uncommitted_changes(), saved_changes(&saved));

    let report = session.undo_call("w1").expect("undo after resume");
    assert_eq!(report.undone.len(), 1);
    assert_eq!(report.undone[0].action, UndoneAction::Deleted);
    assert!(!dir.path().join("a.txt").exists());
    assert_eq!(session.uncommitted_changes().len(), 1);
    rt.block_on(session.shutdown());
}

fn saved_changes(snapshot: &SessionSnapshot) -> Vec<mc_runtime::UncommittedChange> {
    snapshot.changes.iter().map(|record| record.decode().unwrap()).collect()
}

#[test]
fn a_conflict_after_an_external_edit_is_still_detected_after_resume() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let store: Arc<dyn SessionSnapshotStore> = Arc::new(MemorySnapshotStore::new());
    write_two_files(&rt, dir.path(), store.clone(), "chat-b");
    std::fs::write(dir.path().join("b.txt"), "changed outside\n").unwrap();

    let (session, _events) = resume(&rt, dir.path(), store, "chat-b").expect("resume");
    match session.undo_call("w2") {
        Err(UndoFailure::Conflict { conflicts }) => {
            assert_eq!(conflicts.len(), 1);
            assert_eq!(conflicts[0].path, "b.txt");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.txt")).unwrap(),
        "changed outside\n"
    );
    assert_eq!(session.uncommitted_changes().len(), 2, "a refused undo changes nothing");
    rt.block_on(session.shutdown());
}

#[test]
fn undo_is_persisted_so_a_second_resume_does_not_bring_the_change_back() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let store: Arc<dyn SessionSnapshotStore> = Arc::new(MemorySnapshotStore::new());
    write_two_files(&rt, dir.path(), store.clone(), "chat-c");
    let (session, _events) = resume(&rt, dir.path(), store.clone(), "chat-c").expect("resume");
    session.undo_call("w1").expect("undo");
    rt.block_on(session.shutdown());
    let after = store.load_snapshot("chat-c").unwrap().unwrap();
    assert_eq!(after.changes.len(), 1);
    assert_eq!(after.changes[0].call_id, "w2");
}

#[test]
fn old_snapshots_without_changes_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let store: Arc<dyn SessionSnapshotStore> = Arc::new(MemorySnapshotStore::new());
    let saved = write_two_files(&rt, dir.path(), store, "chat-d");
    let mut value = serde_json::to_value(&saved).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("changes")
        .expect("field was written");
    let old: SessionSnapshot = serde_json::from_value(value).expect("old format loads");
    assert!(old.changes.is_empty());
    old.validate().unwrap();
}

#[test]
fn a_corrupt_change_record_is_a_typed_resume_error() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let store: Arc<dyn SessionSnapshotStore> = Arc::new(MemorySnapshotStore::new());
    let mut saved = write_two_files(&rt, dir.path(), store, "chat-e");
    saved.changes[0]
        .after
        .as_mut()
        .expect("added file has an after side")
        .hex = "not-hex".into();
    let error = rt
        .block_on(Session::resume(
            config(dir.path(), Vec::new()),
            rt.handle().clone(),
            saved,
            None,
        ))
        .map(|_| ())
        .expect_err("corrupt changes are refused");
    assert!(matches!(error, ResumeError::InvalidSnapshot(text) if text.contains("w1")));
}

#[test]
fn the_sqlite_chat_store_round_trips_the_change_log() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let chats = Arc::new(SqliteChatStore::open_in_memory().unwrap());
    let store: Arc<dyn SessionSnapshotStore> = chats.clone();
    let saved = write_two_files(&rt, dir.path(), store.clone(), "chat-f");
    assert_eq!(saved.changes.len(), 2);

    let (session, _events) = resume(&rt, dir.path(), store, "chat-f").expect("resume from sqlite");
    assert_eq!(session.uncommitted_changes().len(), 2);
    session.undo_call("w2").expect("undo after a database round trip");
    assert!(!dir.path().join("b.txt").exists());
    rt.block_on(session.shutdown());
    let after = chats.load_snapshot("chat-f").unwrap().unwrap();
    assert_eq!(after.changes.len(), 1);
}
