//! The session persists its automatic chat title through the snapshot store, and a user's `rename` wins
//! (frontend request 8).

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::StopReason;
use mc_runtime::{
    HostConfig, MemorySnapshotStore, ModelRegistry, NewChat, RunState, Session, SessionEvent, SessionEvents,
    SessionOptions, SessionSnapshot, SessionSnapshotStore, SnapshotError, SqliteChatStore, TitleGenerator, TitleWrite,
};
use tokio::runtime::Runtime;

const WAIT: Duration = Duration::from_secs(20);

fn config(root: &Path) -> HostConfig {
    let provider = ScriptedProvider::new(vec![Script::new().text("done").stop(StopReason::EndTurn).build()]);
    let mut config = HostConfig::new(
        root,
        ModelRegistry::from_toml_str("[models.mock]\nprovider = \"prov\"\n").unwrap(),
        "mock",
    );
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    config
}

/// Polls until `pred` holds for an event; returns every event seen up to and including it.
fn until(events: &mut SessionEvents, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        for event in events.drain() {
            let hit = pred(&event);
            seen.push(event);
            if hit {
                return seen;
            }
        }
        assert!(Instant::now() < deadline, "timed out; saw {seen:#?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn finished(event: &SessionEvent) -> bool {
    matches!(
        event,
        SessionEvent::RunState {
            state: RunState::Finished,
            ..
        }
    )
}

fn titled(event: &SessionEvent) -> Option<&str> {
    match event {
        SessionEvent::ChatTitled { title, .. } => Some(title),
        _ => None,
    }
}

/// A generator that waits for the test before answering.
struct Gated {
    release: Mutex<Receiver<()>>,
}

#[async_trait]
impl TitleGenerator for Gated {
    async fn generate(&self, _prompt: &str, _reply: &str) -> Option<String> {
        let release = self.release.lock().unwrap();
        let _ = release.recv_timeout(WAIT);
        Some("Generated title".into())
    }
}

/// Tells the test when the session's title write has finished.
struct Watched {
    inner: Arc<SqliteChatStore>,
    wrote: Mutex<Sender<TitleWrite>>,
}

impl SessionSnapshotStore for Watched {
    fn save_snapshot(&self, snapshot: &SessionSnapshot) -> Result<(), SnapshotError> {
        self.inner.save_snapshot(snapshot)
    }

    fn load_snapshot(&self, session_id: &str) -> Result<Option<SessionSnapshot>, SnapshotError> {
        self.inner.load_snapshot(session_id)
    }

    fn set_title(&self, session_id: &str, title: &str) -> Result<TitleWrite, SnapshotError> {
        let outcome = self.inner.set_title(session_id, title)?;
        let _ = self.wrote.lock().unwrap().send(outcome);
        Ok(outcome)
    }
}

#[test]
fn the_title_is_persisted_before_chat_titled_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let chats = Arc::new(SqliteChatStore::open_in_memory().unwrap());
    let options = SessionOptions {
        id: Some("chat-1".into()),
        store: Some(chats.clone()),
        title_generator: None,
    };
    let (session, mut events) = rt
        .block_on(Session::open_with(config(dir.path()), rt.handle().clone(), options))
        .unwrap();
    session.prompt("Fix the flaky login test\nand more").unwrap();
    let seen = until(&mut events, |event| titled(event).is_some());
    let title = seen.iter().find_map(titled).unwrap().to_owned();
    assert_eq!(title, "Fix the flaky login test");
    assert_eq!(
        chats.get("chat-1").unwrap().unwrap().title,
        title,
        "stored when the event arrives"
    );
    rt.block_on(session.shutdown());
}

#[test]
fn a_user_rename_wins_over_a_late_automatic_title() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let chats = Arc::new(SqliteChatStore::open_in_memory().unwrap());
    let (wrote_tx, wrote_rx) = channel();
    let store = Arc::new(Watched {
        inner: chats.clone(),
        wrote: Mutex::new(wrote_tx),
    });
    let (release_tx, release_rx) = channel();
    let options = SessionOptions {
        id: Some("chat-2".into()),
        store: Some(store),
        title_generator: Some(Arc::new(Gated {
            release: Mutex::new(release_rx),
        })),
    };
    let (session, mut events) = rt
        .block_on(Session::open_with(config(dir.path()), rt.handle().clone(), options))
        .unwrap();
    session.prompt("first prompt").unwrap();
    until(&mut events, finished);

    // The generator is still waiting: the user renames now.
    chats.rename("chat-2", "My own name").unwrap();
    release_tx.send(()).unwrap();
    let outcome = wrote_rx
        .recv_timeout(WAIT)
        .expect("the session tried to store the title");
    assert_eq!(outcome, TitleWrite::KeptUserTitle);
    assert_eq!(chats.get("chat-2").unwrap().unwrap().title, "My own name");

    // The UI is not told to replace the user's title either.
    std::thread::sleep(Duration::from_millis(300));
    assert!(events.drain().iter().all(|event| titled(event).is_none()));
    rt.block_on(session.shutdown());
}

#[test]
fn a_store_without_titles_still_gets_the_event() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let memory = Arc::new(MemorySnapshotStore::new());
    assert_eq!(
        memory.set_title("x", "t").unwrap(),
        TitleWrite::NotStored,
        "default hook is a no-op"
    );
    let options = SessionOptions {
        id: Some("chat-3".into()),
        store: Some(memory),
        title_generator: None,
    };
    let (session, mut events) = rt
        .block_on(Session::open_with(config(dir.path()), rt.handle().clone(), options))
        .unwrap();
    session.prompt("plain").unwrap();
    let seen = until(&mut events, |event| titled(event).is_some());
    assert_eq!(seen.iter().find_map(titled), Some("plain"));
    rt.block_on(session.shutdown());
}

#[test]
fn auto_titles_apply_to_untouched_chats_only() {
    let chats = SqliteChatStore::open_in_memory().unwrap();
    chats.create(NewChat::new("a", "New chat", "mock")).unwrap();
    assert_eq!(chats.set_auto_title("a", "Generated").unwrap(), TitleWrite::Applied);
    assert_eq!(chats.get("a").unwrap().unwrap().title, "Generated");
    assert_eq!(
        chats.set_auto_title("a", "Generated again").unwrap(),
        TitleWrite::Applied,
        "an automatic title can still be replaced by a later automatic one"
    );

    chats.rename("a", "Mine").unwrap();
    assert_eq!(chats.set_auto_title("a", "Late").unwrap(), TitleWrite::KeptUserTitle);
    assert_eq!(chats.get("a").unwrap().unwrap().title, "Mine");

    assert_eq!(chats.set_auto_title("missing", "x").unwrap(), TitleWrite::NotStored);
    assert!(
        chats.set_auto_title("a", "   ").is_err(),
        "an empty title is rejected, not stored"
    );
    let store: &dyn SessionSnapshotStore = &chats;
    assert_eq!(store.set_title("a", "Via trait").unwrap(), TitleWrite::KeptUserTitle);
    assert_eq!(store.set_title("missing", "x").unwrap(), TitleWrite::NotStored);
}
