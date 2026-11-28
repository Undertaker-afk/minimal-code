//! `Session::continue_run`: another run after a stopped one, with a scripted provider and no network.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent, FinishReason,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{
    HostConfig, RunState, Session, SessionError, SessionEvent, SessionEvents, SessionSnapshot, SessionSnapshotStore,
    SqliteChatStore, session::CONTINUE_TEXT,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n";
const WAIT: Duration = Duration::from_secs(20);

struct Harness {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
    dir: tempfile::TempDir,
}

fn config(root: &Path, provider: &Arc<ScriptedProvider>) -> HostConfig {
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    config
}

fn harness(scripts: Vec<Script>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let rt = Runtime::new().unwrap();
    let (session, events) = rt
        .block_on(Session::open(config(dir.path(), &provider), rt.handle().clone()))
        .unwrap();
    Harness {
        rt,
        session,
        events,
        provider,
        dir,
    }
}

impl Harness {
    fn until(&mut self, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    let hit = pred(&event);
                    seen.push(event);
                    if hit {
                        return seen;
                    }
                }
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out; saw {seen:#?}");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryRecvError::Disconnected) => panic!("event stream closed; saw {seen:#?}"),
            }
        }
    }

    fn finish(&mut self) -> (Vec<SessionEvent>, FinishReason) {
        let seen = self.until(|event| {
            matches!(
                event,
                SessionEvent::Agent {
                    event: AgentEvent::Finished(_),
                    ..
                }
            )
        });
        let Some(SessionEvent::Agent {
            event: AgentEvent::Finished(summary),
            ..
        }) = seen.last().cloned()
        else {
            unreachable!()
        };
        (seen, summary.reason)
    }
}

fn messages_of(provider: &ScriptedProvider) -> String {
    provider
        .requests()
        .iter()
        .map(|request| format!("{:?}", request.messages))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn continue_after_interrupt_emits_a_run_and_keeps_a_held_queue() {
    let mut h = harness(vec![
        Script::new().text("working").hang(),
        Script::new().text("kept going").stop(StopReason::EndTurn),
    ]);
    let first = h.session.prompt("do the thing").unwrap();
    h.until(
        |event| matches!(event, SessionEvent::Agent { event: AgentEvent::TextDelta(text), .. } if text == "working"),
    );
    assert!(h.session.cancel());
    let (_, reason) = h.finish();
    assert_eq!(reason, FinishReason::Interrupted);
    assert_eq!(h.session.info().last_finish, Some(FinishReason::Interrupted));
    assert_eq!(h.session.snapshot().last_finish, Some(FinishReason::Interrupted));
    assert_eq!(
        h.session.snapshot().runs.last().unwrap().finish,
        Some(FinishReason::Interrupted)
    );

    h.session.hold_queue().unwrap();
    let queued = h.session.queue("later please").unwrap();
    assert!(h.session.info().queue_held);
    let _ = h.events.drain();

    let second = h.session.continue_run().unwrap();
    assert_eq!(second, first + 1);
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(events[0], SessionEvent::RunStarted { run: second });
    assert_eq!(
        events[1],
        SessionEvent::RunState {
            run: second,
            state: RunState::Running,
        }
    );
    assert!(matches!(
        events.last(),
        Some(SessionEvent::Agent {
            event: AgentEvent::Finished(_),
            ..
        })
    ));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, SessionEvent::QueuedPromptStarted { .. })),
        "a held queue must not start: {events:#?}"
    );
    assert!(h.session.info().queue_held);
    assert_eq!(h.session.queued()[0].id, queued);
    assert_eq!(h.session.snapshot().runs.last().unwrap().prompt, CONTINUE_TEXT);
    let sent = messages_of(&h.provider);
    assert!(sent.contains(CONTINUE_TEXT), "{sent}");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn continue_is_refused_when_fresh_after_done_after_refusal_and_while_running() {
    let mut h = harness(vec![
        Script::new().text("ok").stop(StopReason::EndTurn),
        Script::new().text("no").stop(StopReason::Refusal),
        Script::new().text("slow").hang(),
    ]);
    assert_eq!(h.session.info().last_finish, None);
    assert_eq!(h.session.continue_run(), Err(SessionError::NothingToContinue));

    h.session.prompt("finish cleanly").unwrap();
    assert_eq!(h.finish().1, FinishReason::Done);
    assert_eq!(h.session.continue_run(), Err(SessionError::NothingToContinue));

    h.session.prompt("refuse this").unwrap();
    assert_eq!(h.finish().1, FinishReason::Refused);
    assert_eq!(h.session.continue_run(), Err(SessionError::NothingToContinue));

    h.session.prompt("still going").unwrap();
    assert_eq!(h.session.continue_run(), Err(SessionError::Busy));
    assert!(h.session.cancel());
    assert_eq!(h.finish().1, FinishReason::Interrupted);
    h.rt.block_on(h.session.shutdown());
    assert_eq!(h.session.continue_run(), Err(SessionError::Closed));
}

#[test]
fn continue_after_provider_error_reissues_without_a_new_user_message() {
    let mut h = harness(vec![
        Script::new().fail("boom"),
        Script::new().text("recovered").stop(StopReason::EndTurn),
    ]);
    h.session.prompt("do it").unwrap();
    let (_, reason) = h.finish();
    assert!(
        matches!(reason, FinishReason::Error(ref message) if message.contains("boom")),
        "{reason:?}"
    );

    let run = h.session.continue_run().unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(events[0], SessionEvent::RunStarted { run });
    assert_eq!(
        events[1],
        SessionEvent::RunState {
            run,
            state: RunState::Running,
        }
    );
    assert!(matches!(
        events.last(),
        Some(SessionEvent::Agent {
            event: AgentEvent::Finished(_),
            ..
        })
    ));
    assert_eq!(h.session.snapshot().runs.last().unwrap().prompt, CONTINUE_TEXT);
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 2);
    let continued = format!("{:?}", requests[1].messages);
    assert!(continued.contains("do it"), "{continued}");
    assert!(!continued.contains(CONTINUE_TEXT), "{continued}");
    assert_eq!(h.session.continue_run(), Err(SessionError::NothingToContinue));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn continue_reason_survives_snapshot_and_sqlite_resume() {
    let mut h = harness(vec![
        Script::new().text("working").hang(),
        Script::new().text("kept going").stop(StopReason::EndTurn),
    ]);
    h.session.prompt("do the thing").unwrap();
    h.until(
        |event| matches!(event, SessionEvent::Agent { event: AgentEvent::TextDelta(text), .. } if text == "working"),
    );
    assert!(h.session.cancel());
    assert_eq!(h.finish().1, FinishReason::Interrupted);

    let snap = h.session.snapshot();
    let json = serde_json::to_string(&snap).unwrap();
    let decoded: SessionSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.last_finish, Some(FinishReason::Interrupted));

    let db_dir = tempfile::tempdir().unwrap();
    let store = SqliteChatStore::open(db_dir.path().join("chats.db")).unwrap();
    store.save_snapshot(&snap).unwrap();
    let loaded = store.load_snapshot(h.session.id()).unwrap().unwrap();
    assert_eq!(loaded.last_finish, Some(FinishReason::Interrupted));
    assert_eq!(loaded.runs.last().unwrap().finish, Some(FinishReason::Interrupted));

    let root = h.dir.path().to_path_buf();
    let provider = Arc::clone(&h.provider);
    h.rt.block_on(h.session.shutdown());
    let (session, events) =
        h.rt.block_on(Session::resume(
            config(&root, &provider),
            h.rt.handle().clone(),
            loaded,
            None,
        ))
        .unwrap();
    h.session = session;
    h.events = events;
    h.until(|event| matches!(event, SessionEvent::Resumed { .. }));
    assert_eq!(h.session.info().last_finish, Some(FinishReason::Interrupted));

    let run = h.session.continue_run().unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(events[0], SessionEvent::RunStarted { run });
    assert_eq!(
        events[1],
        SessionEvent::RunState {
            run,
            state: RunState::Running,
        }
    );
    assert!(messages_of(&h.provider).contains(CONTINUE_TEXT));
    h.rt.block_on(h.session.shutdown());
}
