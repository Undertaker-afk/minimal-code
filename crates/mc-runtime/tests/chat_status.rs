//! Per-chat status for the sidebar, kept current by snapshot saves (frontend request 6).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::StopReason;
use mc_runtime::{
    ChatListQuery, ChatStatus, HostConfig, INTERRUPTED_BY_RESTART, Mode, ModelRegistry, RunRecord, RunState,
    SNAPSHOT_VERSION, Session, SessionEvent, SessionOptions, SessionSnapshot, SessionSnapshotStore, SqliteChatStore,
    Usage,
};
use tokio::runtime::Runtime;

fn snapshot(id: &str, revision: u64, state: RunState, detail: Option<&str>) -> SessionSnapshot {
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
            state,
            detail: detail.map(str::to_owned),
            finish: None,
        }],
        transcript: Vec::new(),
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

#[test]
fn every_save_refreshes_the_status_and_list_shows_it() {
    let store = SqliteChatStore::open_in_memory().unwrap();
    store
        .save_snapshot(&snapshot("c1", 1, RunState::Running, None))
        .unwrap();
    assert_eq!(store.get("c1").unwrap().unwrap().status, ChatStatus::Running);
    store
        .save_snapshot(&snapshot("c1", 2, RunState::AwaitingApproval, None))
        .unwrap();
    assert_eq!(store.get("c1").unwrap().unwrap().status, ChatStatus::AwaitingApproval);
    store
        .save_snapshot(&snapshot("c1", 3, RunState::AwaitingInput, None))
        .unwrap();
    assert_eq!(store.get("c1").unwrap().unwrap().status, ChatStatus::AwaitingInput);
    store
        .save_snapshot(&snapshot("c1", 4, RunState::Finished, None))
        .unwrap();
    assert_eq!(store.get("c1").unwrap().unwrap().status, ChatStatus::Idle);

    store
        .save_snapshot(&snapshot("c2", 1, RunState::Failed, Some("budget")))
        .unwrap();
    store
        .save_snapshot(&snapshot("c3", 1, RunState::Cancelled, None))
        .unwrap();
    store
        .save_snapshot(&snapshot("c4", 1, RunState::Failed, Some(INTERRUPTED_BY_RESTART)))
        .unwrap();
    let page = store.list(&ChatListQuery::default()).unwrap();
    let status = |id: &str| page.chats.iter().find(|chat| chat.chat_id == id).unwrap().status;
    assert_eq!(status("c1"), ChatStatus::Idle);
    assert_eq!(status("c2"), ChatStatus::Failed);
    assert_eq!(status("c3"), ChatStatus::Interrupted);
    assert_eq!(status("c4"), ChatStatus::Interrupted);
}

#[test]
fn a_live_session_leaves_the_chat_idle_after_a_finished_run() {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(vec![Script::new().text("done").stop(StopReason::EndTurn).build()]);
    let mut config = HostConfig::new(
        dir.path(),
        ModelRegistry::from_toml_str("[models.mock]\nprovider = \"prov\"\n").unwrap(),
        "mock",
    );
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    let chats = Arc::new(SqliteChatStore::open_in_memory().unwrap());
    let rt = Runtime::new().unwrap();
    let options = SessionOptions {
        id: Some("live".into()),
        store: Some(chats.clone()),
        title_generator: None,
    };
    let (session, mut events) = rt
        .block_on(Session::open_with(config, rt.handle().clone(), options))
        .unwrap();
    session.prompt("hello").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "timed out");
        let done = events.drain().iter().any(|event| {
            matches!(
                event,
                SessionEvent::RunState {
                    state: RunState::Finished,
                    ..
                }
            )
        });
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.block_on(session.shutdown());
    assert_eq!(chats.get("live").unwrap().unwrap().status, ChatStatus::Idle);
}
