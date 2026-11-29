//! `Session` clones share one session; only the last drop closes it (frontend request 1).

use std::{sync::Arc, time::Duration};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::StopReason;
use mc_runtime::{DesktopRuntime, HostConfig, Session, SessionEvent, SessionHandle, SessionOptions};
use mc_tokens::ModelRegistry;
use tokio::runtime::Runtime;

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n";

fn config(dir: &std::path::Path) -> HostConfig {
    let provider = ScriptedProvider::new(vec![Script::new().text("ok").stop(StopReason::EndTurn).build()]);
    let mut config = HostConfig::new(dir, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    config
}

fn closed_seen(events: &mut mc_runtime::SessionEvents) -> bool {
    events.drain().iter().any(|e| matches!(e, SessionEvent::Closed))
}

#[test]
fn dropping_one_clone_keeps_the_session_alive_and_the_last_drop_closes_it() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt
        .block_on(Session::open(config(dir.path()), rt.handle().clone()))
        .unwrap();
    let clone = session.clone();
    assert_eq!(clone.id(), session.id());
    drop(session);
    std::thread::sleep(Duration::from_millis(50));
    assert!(!closed_seen(&mut events), "one clone is still alive");
    clone
        .set_mode(mc_runtime::Mode::Plan)
        .expect("the surviving clone still works");
    drop(clone);
    assert!(closed_seen(&mut events), "the last drop closes");
}

#[test]
fn shutdown_from_any_clone_closes_for_all() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt
        .block_on(Session::open(config(dir.path()), rt.handle().clone()))
        .unwrap();
    let clone = session.clone();
    rt.block_on(clone.shutdown());
    assert!(closed_seen(&mut events));
    assert!(
        session.set_mode(mc_runtime::Mode::Plan).is_err(),
        "closed for every clone"
    );
    drop(session);
    drop(clone);
    assert!(!closed_seen(&mut events), "Closed is emitted once");
}

#[test]
fn handle_splits_and_rejoins() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = DesktopRuntime::start().unwrap();
    let handle = futures_block(SessionHandle::open(
        &runtime,
        config(dir.path()),
        SessionOptions::default(),
    ))
    .unwrap();
    let id = handle.session().id().to_owned();
    let (session, events) = handle.into_parts();
    assert_eq!(session.id(), id);
    let mut rejoined = SessionHandle::from_parts(session, events);
    assert!(rejoined.drain().iter().all(|e| !matches!(e, SessionEvent::Closed)));
}

fn futures_block<T>(future: impl std::future::Future<Output = T>) -> T {
    Runtime::new().unwrap().block_on(future)
}
