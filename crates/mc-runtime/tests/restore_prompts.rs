//! A question or command approval open at save time comes back on resume and its answer continues the work.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent, FinishReason,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{
    ApprovalError, ApprovalOutcome, ApprovalReply, HostConfig, MemorySnapshotStore, PendingPrompt, QuestionError,
    QuestionOutcome, RunState, Session, SessionEvent, SessionEvents, SessionOptions, SessionSnapshot,
    SessionSnapshotStore,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n";
const WAIT: Duration = Duration::from_secs(20);
const ONE: &str = r#"{"q":[{"text":"Keep the wrapper?","options":["yes","no"]}]}"#;

struct Resumed {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
    root: PathBuf,
    _dir: tempfile::TempDir,
}

fn config(root: &Path, provider: &Arc<ScriptedProvider>) -> HostConfig {
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    config.approve_commands = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    config
}

fn wait<T>(mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn until(events: &mut SessionEvents, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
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
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "timed out; saw {seen:#?}");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryRecvError::Disconnected) => panic!("event stream closed; saw {seen:#?}"),
        }
    }
}

fn finished(events: &mut SessionEvents) -> Vec<SessionEvent> {
    until(events, |event| {
        matches!(
            event,
            SessionEvent::Agent {
                event: AgentEvent::Finished(_),
                ..
            }
        )
    })
}

fn marker_command(file: &str) -> String {
    if cfg!(windows) {
        format!("Set-Content -Path {file} -Value marker")
    } else {
        format!("touch {file}")
    }
}

fn run_call(cmd: &str) -> Script {
    Script::new()
        .call("c1", "run", &format!(r#"{{"cmd":"{cmd}"}}"#))
        .stop(StopReason::ToolUse)
}

fn ask_call() -> Script {
    Script::new().call("a1", "ask", ONE).stop(StopReason::ToolUse)
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
}

fn messages_of(provider: &ScriptedProvider) -> String {
    provider
        .requests()
        .iter()
        .map(|request| format!("{:?}", request.messages))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs `first` until `ready` sees a prompt, takes the snapshot saved with it open (the "crash"), drops the old
/// session and resumes the snapshot on a provider scripted with `second`.
fn crash_with_prompt(first: Vec<Script>, second: Vec<Script>, ready: fn(&SessionEvent) -> bool) -> Resumed {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let store = Arc::new(MemorySnapshotStore::new());
    let provider = ScriptedProvider::new(first.into_iter().map(Script::build).collect());
    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt
        .block_on(Session::open_with(
            config(&root, &provider),
            rt.handle().clone(),
            SessionOptions {
                id: Some("chat-1".into()),
                store: Some(store.clone()),
                title_generator: None,
            },
        ))
        .unwrap();
    session.prompt("refactor the api").unwrap();
    until(&mut events, ready);
    let snapshot: SessionSnapshot = wait(|| {
        store
            .load_snapshot("chat-1")
            .unwrap()
            .filter(|snapshot| !snapshot.pending_prompts.is_empty())
    });
    assert_eq!(snapshot.runs.last().unwrap().prompt, "refactor the api");
    drop(session);
    drop(events);

    let provider = ScriptedProvider::new(second.into_iter().map(Script::build).collect());
    let (session, events) = rt
        .block_on(Session::resume(
            config(&root, &provider),
            rt.handle().clone(),
            snapshot,
            None,
        ))
        .unwrap();
    Resumed {
        rt,
        session,
        events,
        provider,
        root,
        _dir: dir,
    }
}

fn asked(events: &[SessionEvent]) -> Option<(u64, u64)> {
    events.iter().find_map(|event| match event {
        SessionEvent::QuestionAsked { run, id, .. } => Some((*run, id.0)),
        _ => None,
    })
}

#[test]
fn a_pending_question_is_restored_and_its_answer_continues_the_work() {
    let mut r = crash_with_prompt(vec![ask_call()], vec![done("kept")], |e| {
        matches!(e, SessionEvent::QuestionAsked { .. })
    });
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::QuestionAsked { .. }));
    let (old_run, id) = asked(&seen).unwrap();
    assert_eq!(old_run, 1);
    // The interrupted prompt is not queued twice: the question stands for it.
    assert!(r.session.queued().is_empty());
    let record = r.session.snapshot().runs.last().cloned().unwrap();
    assert_eq!(record.state, RunState::Failed);
    assert_eq!(r.session.snapshot().pending_prompts.len(), 1);

    assert_eq!(
        r.session
            .answer_question(mc_runtime::QuestionId(id), vec!["maybe".into()]),
        Err(QuestionError::NotAnOption { index: 0 })
    );
    r.session
        .answer_question(mc_runtime::QuestionId(id), vec!["yes".into()])
        .unwrap();
    let seen = finished(&mut r.events);
    assert!(seen.iter().any(|e| matches!(
        e,
        SessionEvent::QuestionResolved {
            outcome: QuestionOutcome::Answered,
            ..
        }
    )));
    assert!(seen.iter().any(|e| matches!(
        e,
        SessionEvent::Agent {
            event: AgentEvent::Finished(summary),
            ..
        } if summary.reason == FinishReason::Done
    )));
    let sent = messages_of(&r.provider);
    assert!(sent.contains("refactor the api"));
    assert!(sent.contains("Keep the wrapper?"));
    assert!(sent.contains("1: yes"));
    assert!(r.session.snapshot().pending_prompts.is_empty());
    assert_eq!(
        r.session
            .answer_question(mc_runtime::QuestionId(id), vec!["yes".into()]),
        Err(QuestionError::AlreadyAnswered)
    );
    r.rt.block_on(r.session.shutdown());
}

#[test]
fn a_restored_question_goes_stale_when_another_run_starts_and_its_prompt_is_requeued() {
    let mut r = crash_with_prompt(vec![ask_call()], vec![done("hello")], |e| {
        matches!(e, SessionEvent::QuestionAsked { .. })
    });
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::QuestionAsked { .. }));
    let (_, id) = asked(&seen).unwrap();
    r.session.prompt("something else").unwrap();
    let seen = finished(&mut r.events);
    assert!(seen.iter().any(|e| matches!(
        e,
        SessionEvent::QuestionResolved {
            outcome: QuestionOutcome::Cancelled,
            ..
        }
    )));
    assert_eq!(
        r.session
            .answer_question(mc_runtime::QuestionId(id), vec!["yes".into()]),
        Err(QuestionError::Stale)
    );
    let queued = r.session.queued();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].text, "refactor the api");
    assert_eq!(
        r.session
            .answer_question(mc_runtime::QuestionId(99), vec!["yes".into()]),
        Err(QuestionError::Unknown)
    );
    r.rt.block_on(r.session.shutdown());
}

fn approval(events: &[SessionEvent]) -> Option<(u64, u64, String)> {
    events.iter().find_map(|event| match event {
        SessionEvent::ApprovalRequested(request) => Some((request.run, request.id, request.command.clone())),
        _ => None,
    })
}

#[test]
fn a_restored_approval_runs_the_command_once_when_allowed() {
    let command = marker_command("marker.txt");
    let mut r = crash_with_prompt(
        vec![run_call(&command)],
        vec![run_call(&command), run_call(&command), done("ran")],
        |e| matches!(e, SessionEvent::ApprovalRequested(_)),
    );
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::ApprovalRequested(_)));
    let (run, id, shown) = approval(&seen).unwrap();
    assert_eq!(shown, command);
    assert!(r.session.queued().is_empty());

    r.session.respond_approval(run, id, ApprovalReply::allow()).unwrap();
    // The first rerun of the same command needs no new prompt; a second identical one asks again.
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::ApprovalRequested(_)));
    assert!(
        seen.iter().any(|e| matches!(
            e,
            SessionEvent::ApprovalResolved {
                outcome: ApprovalOutcome::Allowed,
                ..
            }
        )),
        "{seen:#?}"
    );
    assert!(r.root.join("marker.txt").exists());
    let (run2, id2, _) = approval(&seen).unwrap();
    assert_ne!(id2, id, "a new request must not reuse the restored id");
    r.session.respond_approval(run2, id2, ApprovalReply::deny()).unwrap();
    finished(&mut r.events);
    let sent = messages_of(&r.provider);
    assert!(sent.contains("refactor the api"));
    assert!(sent.contains("The user approved it"));
    assert_eq!(
        r.session.respond_approval(run, id, ApprovalReply::allow()),
        Err(ApprovalError::AlreadyAnswered)
    );
    r.rt.block_on(r.session.shutdown());
}

#[test]
fn a_restored_approval_that_is_denied_never_runs() {
    let command = marker_command("denied.txt");
    let mut r = crash_with_prompt(vec![run_call(&command)], vec![done("ok")], |e| {
        matches!(e, SessionEvent::ApprovalRequested(_))
    });
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::ApprovalRequested(_)));
    let (run, id, _) = approval(&seen).unwrap();
    assert_eq!(
        r.session.respond_approval(run + 1, id, ApprovalReply::allow()),
        Err(ApprovalError::Stale)
    );
    assert_eq!(
        r.session.respond_approval(
            run,
            id,
            ApprovalReply::Allow {
                command: Some("  ".into()),
                remember: mc_runtime::Remember::Once
            }
        ),
        Err(ApprovalError::EmptyCommand)
    );
    r.session.respond_approval(run, id, ApprovalReply::deny()).unwrap();
    let seen = finished(&mut r.events);
    assert!(seen.iter().any(|e| matches!(
        e,
        SessionEvent::ApprovalResolved {
            outcome: ApprovalOutcome::Denied,
            ..
        }
    )));
    assert!(!r.root.join("denied.txt").exists());
    assert!(messages_of(&r.provider).contains("The user denied it"));
    r.rt.block_on(r.session.shutdown());
}

#[test]
fn a_restored_approval_goes_stale_when_another_run_starts() {
    let command = marker_command("stale.txt");
    let mut r = crash_with_prompt(vec![run_call(&command)], vec![done("hi")], |e| {
        matches!(e, SessionEvent::ApprovalRequested(_))
    });
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::ApprovalRequested(_)));
    let (run, id, _) = approval(&seen).unwrap();
    r.session.prompt("something else").unwrap();
    finished(&mut r.events);
    assert_eq!(
        r.session.respond_approval(run, id, ApprovalReply::allow()),
        Err(ApprovalError::Stale)
    );
    assert!(!r.root.join("stale.txt").exists());
    assert_eq!(r.session.queued().len(), 1);
    r.rt.block_on(r.session.shutdown());
}

#[test]
fn an_unanswered_prompt_survives_a_second_restart() {
    let mut r = crash_with_prompt(vec![ask_call()], vec![done("kept")], |e| {
        matches!(e, SessionEvent::QuestionAsked { .. })
    });
    until(&mut r.events, |e| matches!(e, SessionEvent::QuestionAsked { .. }));
    let again = r.session.snapshot();
    assert_eq!(again.pending_prompts.len(), 1);
    assert!(matches!(again.pending_prompts[0], PendingPrompt::Question { .. }));
    let provider = ScriptedProvider::new(vec![done("kept").build()]);
    let (session, mut events) =
        r.rt.block_on(Session::resume(
            config(&r.root, &provider),
            r.rt.handle().clone(),
            again,
            None,
        ))
        .unwrap();
    let seen = until(&mut events, |e| matches!(e, SessionEvent::QuestionAsked { .. }));
    let (_, id) = asked(&seen).unwrap();
    assert!(session.queued().is_empty());
    session
        .answer_question(mc_runtime::QuestionId(id), vec!["no".into()])
        .unwrap();
    finished(&mut events);
    assert!(messages_of(&provider).contains("1: no"));
    r.rt.block_on(session.shutdown());
}

#[test]
fn the_reference_reducer_shows_the_restored_prompt_and_clears_it_on_the_answer() {
    use mc_runtime::desktop::{ChatView, apply};
    let mut r = crash_with_prompt(vec![ask_call()], vec![done("kept")], |e| {
        matches!(e, SessionEvent::QuestionAsked { .. })
    });
    let mut view = ChatView::new("mock-a");
    let seen = until(&mut r.events, |e| matches!(e, SessionEvent::QuestionAsked { .. }));
    for event in &seen {
        apply(&mut view, event);
    }
    assert!(view.resumed.is_some());
    assert_eq!(view.questions.len(), 1);
    assert_eq!(view.questions[0].outcome, None);
    let id = view.questions[0].id;
    r.session.answer_question(id, vec!["yes".into()]).unwrap();
    for event in finished(&mut r.events) {
        apply(&mut view, &event);
    }
    assert_eq!(
        view.question(id).and_then(|q| q.outcome),
        Some(QuestionOutcome::Answered)
    );
    r.rt.block_on(r.session.shutdown());
}
