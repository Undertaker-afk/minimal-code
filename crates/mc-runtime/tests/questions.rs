//! `ask`: the session waits for an answer, cancel and shutdown resolve it, and headless hosts omit the tool.

use std::time::{Duration, Instant};

use mc_agent::{
    AgentEvent, InjectKind,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{
    HostConfig, Mode, QuestionError, QuestionId, QuestionOutcome, RunId, RunState, Session, SessionEvent,
    SessionEvents, workspace_registry,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n";
const WAIT: Duration = Duration::from_secs(20);

struct Harness {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: std::sync::Arc<ScriptedProvider>,
}

fn harness(scripts: Vec<Script>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    let scripted = provider.clone();
    config.providers = std::sync::Arc::new(move |_| Ok(scripted.clone()));
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    Harness {
        rt,
        session,
        events,
        provider,
    }
}

fn ask(id: &str, args: &str) -> Script {
    Script::new().call(id, "ask", args).stop(StopReason::ToolUse)
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
}

const ONE: &str = r#"{"q":[{"text":"Keep the wrapper?","options":["yes","no"]}]}"#;
const TWO: &str = r#"{"q":[{"text":"Keep the old API as a deprecated wrapper?","options":["yes","no"]},{"text":"What should remain?"}]}"#;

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

    fn finish(&mut self) -> Vec<SessionEvent> {
        self.until(|event| {
            matches!(
                event,
                SessionEvent::Agent {
                    event: AgentEvent::Finished(_),
                    ..
                }
            )
        })
    }

    fn asked(&mut self) -> (RunId, QuestionId, String) {
        let seen = self.until(|event| matches!(event, SessionEvent::QuestionAsked { .. }));
        match seen.last() {
            Some(SessionEvent::QuestionAsked { run, id, call_id, .. }) => (*run, *id, call_id.clone()),
            _ => unreachable!(),
        }
    }
}

fn states(events: &[SessionEvent]) -> Vec<RunState> {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEvent::RunState { state, .. } => Some(*state),
            _ => None,
        })
        .collect()
}

fn ask_result(events: &[SessionEvent]) -> Option<(String, bool)> {
    events.iter().find_map(|event| match event {
        SessionEvent::Agent {
            event: AgentEvent::ToolResult {
                name, text, is_error, ..
            },
            ..
        } if name == "ask" => Some((text.clone(), *is_error)),
        _ => None,
    })
}

fn resolved(events: &[SessionEvent]) -> Option<QuestionOutcome> {
    events.iter().find_map(|event| match event {
        SessionEvent::QuestionResolved { outcome, .. } => Some(*outcome),
        _ => None,
    })
}

#[test]
fn an_answer_returns_one_line_and_clears_the_wait() {
    let mut h = harness(vec![ask("q1", ONE), done("noted")]);
    let run = h.session.prompt("check the wrapper").unwrap();
    let (asked_run, id, call_id) = h.asked();
    assert_eq!((asked_run, call_id.as_str()), (run, "q1"));
    let waiting = h.until(|event| {
        matches!(
            event,
            SessionEvent::RunState {
                state: RunState::AwaitingInput,
                ..
            }
        )
    });
    assert!(states(&waiting).contains(&RunState::AwaitingInput));
    assert_eq!(h.session.info().run_state, Some(RunState::AwaitingInput));
    h.session.answer_question(id, vec!["yes".into()]).unwrap();
    let events = h.finish();
    let (text, is_error) = ask_result(&events).unwrap();
    assert!(!is_error, "{text}");
    assert_eq!(text, "1: yes");
    assert_eq!(resolved(&events), Some(QuestionOutcome::Answered));
    assert_eq!(
        h.session.answer_question(id, vec!["no".into()]),
        Err(QuestionError::AlreadyAnswered)
    );
    assert_eq!(
        h.session.answer_question(QuestionId(99), vec!["yes".into()]),
        Err(QuestionError::Unknown)
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn several_questions_join_into_one_answer_line() {
    let mut h = harness(vec![ask("q2", TWO), done("noted")]);
    h.session.prompt("two questions").unwrap();
    let (_, id, _) = h.asked();
    h.until(|event| {
        matches!(
            event,
            SessionEvent::RunState {
                state: RunState::AwaitingInput,
                ..
            }
        )
    });
    h.session
        .answer_question(id, vec!["yes".into(), "keep wrapper".into()])
        .unwrap();
    let events = h.finish();
    let (text, is_error) = ask_result(&events).unwrap();
    assert!(!is_error, "{text}");
    assert_eq!(text, "1: yes · 2: keep wrapper");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn cancel_while_waiting_resolves_the_question_and_a_late_answer_is_stale() {
    let mut h = harness(vec![ask("q1", ONE), done("should not run")]);
    let run = h.session.prompt("ask").unwrap();
    let (_, id, _) = h.asked();
    h.until(|event| {
        matches!(
            event,
            SessionEvent::RunState {
                state: RunState::AwaitingInput,
                ..
            }
        )
    });
    assert!(h.session.cancel());
    let events = h.finish();
    assert!(events.iter().any(|event| matches!(
        event,
        SessionEvent::QuestionResolved {
            run: resolved_run,
            outcome: QuestionOutcome::Cancelled,
            ..
        } if *resolved_run == run
    )));
    let (text, is_error) = ask_result(&events).unwrap();
    assert!(is_error, "{text}");
    assert!(text.contains("cancelled"), "{text}");
    let run_states = states(&events);
    assert!(run_states.contains(&RunState::Cancelling), "{run_states:?}");
    assert_eq!(
        h.session.answer_question(id, vec!["yes".into()]),
        Err(QuestionError::Stale)
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn shutdown_cancels_a_pending_question() {
    let mut h = harness(vec![ask("q1", ONE)]);
    h.session.prompt("ask").unwrap();
    let (_, id, _) = h.asked();
    h.rt.block_on(h.session.shutdown());
    let events = h.events.drain();
    assert!(events.iter().any(|event| matches!(
        event,
        SessionEvent::QuestionResolved {
            outcome: QuestionOutcome::Cancelled,
            ..
        }
    )));
    assert!(events.iter().any(|event| matches!(event, SessionEvent::Closed)));
    assert_eq!(
        h.session.answer_question(id, vec!["yes".into()]),
        Err(QuestionError::Stale)
    );
}

#[test]
fn steering_while_a_question_is_pending_is_delivered_with_the_answer() {
    let mut h = harness(vec![ask("q1", ONE), done("noted")]);
    let run = h.session.prompt("ask").unwrap();
    let (_, id, _) = h.asked();
    h.until(|event| {
        matches!(
            event,
            SessionEvent::RunState {
                state: RunState::AwaitingInput,
                ..
            }
        )
    });
    assert_eq!(h.session.steer("prefer the wrapper"), Ok(run));
    assert_eq!(h.session.info().run_state, Some(RunState::AwaitingInput));
    let quiet = {
        std::thread::sleep(Duration::from_millis(40));
        h.events.drain()
    };
    assert!(
        quiet.iter().all(|event| matches!(
            event,
            SessionEvent::Agent {
                event: AgentEvent::ToolStarted { .. }
                    | AgentEvent::ToolArgsDelta { .. }
                    | AgentEvent::ToolRunning { .. },
                ..
            }
        )),
        "nothing moves until the answer: {quiet:?}"
    );
    h.session.answer_question(id, vec!["yes".into()]).unwrap();
    let events = h.finish();
    assert!(events.iter().any(|event| matches!(
        event,
        SessionEvent::Agent {
            event: AgentEvent::UserMessage { text, kind: InjectKind::Steer },
            ..
        } if text == "prefer the wrapper"
    )));
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 2);
    let second = format!("{:?}", requests[1].messages);
    assert!(
        second.contains("1: yes") && second.contains("prefer the wrapper"),
        "{second}"
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn invalid_answers_stay_pending_until_a_valid_one_arrives() {
    let mut h = harness(vec![ask("q2", TWO), done("noted")]);
    h.session.prompt("ask").unwrap();
    let (_, id, _) = h.asked();
    h.until(|event| {
        matches!(
            event,
            SessionEvent::RunState {
                state: RunState::AwaitingInput,
                ..
            }
        )
    });
    assert_eq!(
        h.session.answer_question(id, vec!["yes".into()]),
        Err(QuestionError::WrongCount { expected: 2, actual: 1 })
    );
    assert_eq!(
        h.session.answer_question(id, vec!["yes".into(), "  ".into()]),
        Err(QuestionError::Empty { index: 1 })
    );
    assert_eq!(
        h.session
            .answer_question(id, vec!["maybe".into(), "keep wrapper".into()]),
        Err(QuestionError::NotAnOption { index: 0 })
    );
    assert_eq!(h.session.info().run_state, Some(RunState::AwaitingInput));
    h.session
        .answer_question(id, vec![" yes ".into(), " keep wrapper ".into()])
        .unwrap();
    let events = h.finish();
    let (text, is_error) = ask_result(&events).unwrap();
    assert!(!is_error, "{text}");
    assert_eq!(text, "1: yes · 2: keep wrapper");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn too_many_questions_error_without_waiting() {
    let mut h = harness(vec![
        ask(
            "q5",
            r#"{"q":[{"text":"1"},{"text":"2"},{"text":"3"},{"text":"4"},{"text":"5"}]}"#,
        ),
        done("stopped"),
    ]);
    let started = Instant::now();
    h.session.prompt("too many").unwrap();
    let events = h.finish();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, SessionEvent::QuestionAsked { .. }))
    );
    let (text, is_error) = ask_result(&events).unwrap();
    assert!(is_error, "{text}");
    assert!(text.contains("1 to 4"), "{text}");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn plan_mode_allows_ask_and_still_refuses_writes() {
    let mut h = harness(vec![
        ask("q1", ONE),
        done("drafted"),
        Script::new()
            .call("w1", "write", r#"{"path":"new.txt","content":"hi\n"}"#)
            .stop(StopReason::ToolUse),
        done("no write"),
    ]);
    h.session.set_mode(Mode::Plan).unwrap();
    h.session.prompt("ask first").unwrap();
    let (_, id, _) = h.asked();
    h.session.answer_question(id, vec!["no".into()]).unwrap();
    let events = h.finish();
    let (text, is_error) = ask_result(&events).unwrap();
    assert!(!is_error, "{text}");
    assert_eq!(text, "1: no");
    assert!(!text.contains("Plan mode"));

    h.session.prompt("now write").unwrap();
    let events = h.finish();
    let write = events.iter().find_map(|event| match event {
        SessionEvent::Agent {
            event: AgentEvent::ToolResult {
                name, text, is_error, ..
            },
            ..
        } if name == "write" => Some((text.clone(), *is_error)),
        _ => None,
    });
    let (text, is_error) = write.unwrap();
    assert!(
        is_error && text.contains("Plan mode permits only read, search, plan and ask"),
        "{text}"
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn headless_registry_does_not_register_ask() {
    let dir = tempfile::tempdir().unwrap();
    let registry = workspace_registry(dir.path(), Vec::new()).unwrap();
    let names: Vec<_> = registry.names().collect();
    assert!(names.contains(&"read") && names.contains(&"plan"));
    assert!(!names.contains(&"ask"));
}
