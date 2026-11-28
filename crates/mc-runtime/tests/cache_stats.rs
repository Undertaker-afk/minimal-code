//! Cache ratios reach `SessionInfo` through the real agent event stream.

use std::{sync::Arc, time::Duration, time::Instant};

use mc_agent::AgentEvent;
use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::{Event, StopReason, Usage};
use mc_runtime::{HostConfig, Session, SessionEvent};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock]\nprovider = \"mock\"\n";

#[test]
fn session_info_exposes_turn_and_session_cache_ratios() {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(vec![
        Script::new()
            .event(Event::Usage(Usage {
                input: 50,
                cache_write: 0,
                cache_read: 50,
                output: 5,
                reasoning: 0,
            }))
            .text("done")
            .stop(StopReason::EndTurn)
            .build(),
    ]);
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();

    session.prompt("hi").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match events.try_recv() {
            Ok(SessionEvent::Agent {
                event: AgentEvent::Finished(_),
                ..
            }) => break,
            Ok(_) => {}
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "run did not finish");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(other) => panic!("event stream closed: {other}"),
        }
    }

    let info = session.info();
    assert_eq!(info.cache.turn_input, 100);
    assert_eq!(info.cache.turn_cache_read, 50);
    assert_eq!(info.cache.turn_hit_ratio, 0.5);
    assert_eq!(info.cache.session_input, 100);
    assert_eq!(info.cache.session_cache_read, 50);
    assert_eq!(info.cache.session_hit_ratio, 0.5);
    assert_eq!(info.cache.last_miss_cause, None, "the request was a cache hit");
    rt.block_on(session.shutdown());
}
