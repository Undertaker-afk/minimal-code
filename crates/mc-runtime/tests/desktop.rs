//! Desktop bridge: runtime lifetime, open/resume off Tokio, event polling, reducer and fixture.

use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_agent::{AgentEvent, CommandState, FinishReason, InjectKind};
use mc_llm::StopReason;
use mc_runtime::desktop::{
    ChatView, DesktopRuntime, DisplayRow, SessionHandle, ToolRowState, UserKind, apply, apply_all,
};
use mc_runtime::fixtures::{
    APPROVAL_ID, BUILD_TURN_PROMPT, EDIT_CALL, READ_CALL, RUN_CALL, RUN_COMMAND, TURN_DONE, TURN_EDIT, TURN_READ,
    TURN_RUN, build_turn,
};
use mc_runtime::{
    ApprovalDecision, ApprovalOutcome, HostConfig, MemorySnapshotStore, Mode, Question, QuestionId, QuestionOutcome,
    QueueId, QueuedPrompt, ResumeError, RunState, SessionEvent, SessionOptions,
};
use mc_tokens::ModelRegistry;
use tokio::runtime::Handle;

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n[models.mock-b]\nprovider = \"prov-b\"\n";
const WAIT: Duration = Duration::from_secs(30);

struct ThreadWake(thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls `future` on this thread with a hand-rolled waker. There is no Tokio context here.
fn drive<T>(future: impl Future<Output = T>) -> T {
    assert!(Handle::try_current().is_err(), "drive() polls outside a Tokio runtime");
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    let mut context = Context::from_waker(&waker);
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Handle::try_current().is_err(), "poll re-entered Tokio");
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                assert!(Instant::now() < deadline, "timed out waiting for the desktop bridge");
                thread::park_timeout(Duration::from_millis(50));
            }
        }
    }
}

fn next_event(handle: &mut SessionHandle) -> Option<SessionEvent> {
    drive(std::future::poll_fn(|context| handle.poll_event(context)))
}

fn config(root: &std::path::Path, provider: Arc<ScriptedProvider>) -> HostConfig {
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    config
}

fn note_tag() -> String {
    let norm = mc_store::Normalized::from_bytes(b"alpha\n").unwrap();
    let bytes = mc_store::canonical_bytes(&norm.lines, norm.final_newline);
    mc_store::mint_tag(&bytes, |_| None).tag.to_string()
}

fn shape(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter(|event| !matches!(event, SessionEvent::ChatTitled { .. }))
        .map(shape_one)
        .collect()
}

/// The approved `run` emits five facts from two tasks. Their order can swap; the set does not. The turn's
/// `usage` comes from the agent loop and can also land inside that window (seen on Linux CI); it belongs
/// right before it, where the fixture records it.
fn canonical_shape(events: &[SessionEvent]) -> Vec<String> {
    let mut labels = shape(events);
    let approval = format!("approval {APPROVAL_ID} {RUN_CALL} {RUN_COMMAND}");
    let running = format!("running {RUN_CALL} run");
    let resolved = format!("resolved {APPROVAL_ID} Allowed");
    let result = format!("result {RUN_CALL} run ok exited:0");
    let approval_at = labels
        .iter()
        .position(|label| label == &approval)
        .expect("approval event");
    let running_at = labels
        .iter()
        .position(|label| label == &running)
        .expect("run ToolRunning");
    let result_at = labels.iter().position(|label| label == &result).expect("run result");
    let start = approval_at.min(running_at);
    assert!(start < result_at, "approval window landed after the result: {labels:?}");
    let mut window = labels[start..result_at].to_vec();
    let usages: Vec<String> = window.iter().filter(|label| *label == "usage").cloned().collect();
    window.retain(|label| label != "usage");
    let expected = vec![
        approval,
        "state 1 awaiting_approval".to_owned(),
        running,
        resolved,
        "state 1 running".to_owned(),
    ];
    window.sort();
    let mut sorted = expected.clone();
    sorted.sort();
    assert_eq!(window, sorted, "approval window changed");
    labels.splice(start..result_at, usages.into_iter().chain(expected));
    labels
}

fn shape_one(event: &SessionEvent) -> String {
    match event {
        SessionEvent::RunStarted { run } => format!("start {run}"),
        SessionEvent::RunState { run, state } => format!("state {run} {state}"),
        SessionEvent::Agent { event, .. } => agent_shape(event),
        SessionEvent::ApprovalRequested(request) => {
            format!("approval {} {} {}", request.id, request.call_id, request.command)
        }
        SessionEvent::ApprovalResolved { id, outcome, .. } => format!("resolved {id} {outcome:?}"),
        SessionEvent::ChangesUpdated { call_id, changes, .. } => format!("changes {call_id} {}", changes.len()),
        SessionEvent::ChatTitled { .. } => "titled".to_owned(),
        SessionEvent::PatchResolved { call_id, .. } => format!("patch-target {call_id}"),
        other => format!("other {other:?}"),
    }
}

fn agent_shape(event: &AgentEvent) -> String {
    match event {
        AgentEvent::TextDelta(text) => format!("text {text}"),
        AgentEvent::ToolStarted { id, name } => format!("started {id} {name}"),
        AgentEvent::ToolArgsDelta { id, .. } => format!("args {id}"),
        AgentEvent::ToolRunning { id, name } => format!("running {id} {name}"),
        AgentEvent::ToolResult {
            id,
            name,
            is_error,
            command,
            ..
        } => {
            let flag = if *is_error { "err" } else { "ok" };
            let command = match command {
                Some(command) => match command.exit_code {
                    Some(code) => format!("{}:{code}", command.state.label()),
                    None => command.state.label().to_owned(),
                },
                None => "-".to_owned(),
            };
            format!("result {id} {name} {flag} {command}")
        }
        AgentEvent::Usage { .. } => "usage".to_owned(),
        AgentEvent::TurnDone { .. } => "turn".to_owned(),
        AgentEvent::PatchPreview { id, .. } => format!("preview {id}"),
        AgentEvent::Finished(summary) => format!("finished {}", finish_name(&summary.reason)),
        other => format!("agent {other:?}"),
    }
}

fn finish_name(reason: &FinishReason) -> &'static str {
    match reason {
        FinishReason::Done => "done",
        FinishReason::Interrupted => "interrupted",
        FinishReason::Budget(_) => "budget",
        FinishReason::Refused => "refused",
        FinishReason::Truncated => "truncated",
        FinishReason::NeedsUser(_) => "needs_user",
        FinishReason::Error(_) => "error",
    }
}

#[test]
fn runtime_starts_once_and_drop_returns() {
    let first = DesktopRuntime::start().unwrap();
    let handle = first.handle().clone();
    assert_eq!(handle.id(), first.handle().id());
    let (tx, rx) = std::sync::mpsc::channel();
    first.handle().spawn(async move {
        tx.send(7).unwrap();
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 7);

    first.handle().spawn(std::future::pending::<()>());
    let started = Instant::now();
    drop(first);
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "drop hung for {:?}",
        started.elapsed()
    );

    let second = DesktopRuntime::start().unwrap();
    assert_ne!(handle.id(), second.handle().id());
    let (tx, rx) = std::sync::mpsc::channel();
    second.handle().spawn(async move {
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(second);
}

#[test]
fn open_from_a_non_tokio_thread_polls_events_and_shuts_down() {
    assert!(Handle::try_current().is_err());
    let runtime = DesktopRuntime::start().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(vec![Script::new().text("hello").stop(StopReason::EndTurn).build()]);
    let mut handle = drive(SessionHandle::open(
        &runtime,
        config(directory.path(), provider),
        SessionOptions::default(),
    ))
    .expect("open");
    assert!(handle.try_recv().is_err());
    handle.session().prompt("hi").unwrap();

    let mut saw_text = false;
    let mut finished = false;
    while !finished {
        match next_event(&mut handle) {
            Some(SessionEvent::Agent {
                event: AgentEvent::TextDelta(text),
                ..
            }) => {
                assert_eq!(text, "hello");
                saw_text = true;
            }
            Some(SessionEvent::Agent {
                event: AgentEvent::Finished(summary),
                ..
            }) => {
                assert_eq!(summary.reason, FinishReason::Done);
                finished = true;
            }
            Some(_) => {}
            None => panic!("event stream closed before Finished"),
        }
    }
    assert!(saw_text);

    let (done, mut events) = handle.shutdown_on(&runtime);
    drive(done);
    assert!(events.drain().iter().any(|event| matches!(event, SessionEvent::Closed)));
}

#[test]
fn open_reports_configuration_errors_without_a_tokio_context() {
    let runtime = DesktopRuntime::start().unwrap();
    let mut config = HostConfig::new(
        std::env::temp_dir(),
        ModelRegistry::from_toml_str(REGISTRY).unwrap(),
        "missing",
    );
    config.bare = true;
    let error = drive(SessionHandle::open(&runtime, config, SessionOptions::default())).expect_err("unknown model");
    assert!(!error.is_empty(), "{error}");
}

#[test]
fn resume_from_store_runs_off_tokio_and_unknown_ids_fail() {
    let runtime = DesktopRuntime::start().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(Vec::new());
    let store = Arc::new(MemorySnapshotStore::new());
    let mut config = config(directory.path(), provider);
    let missing = drive(SessionHandle::resume_from_store(
        &runtime,
        config.clone(),
        store.clone(),
        "missing",
    ))
    .expect_err("absent snapshot");
    assert_eq!(missing, ResumeError::NotFound("missing".into()));

    let options = SessionOptions {
        id: Some("chat-1".into()),
        store: Some(store.clone()),
        title_generator: None,
    };
    let handle = drive(SessionHandle::open(&runtime, config.clone(), options)).expect("open");
    drive(handle.session().flush_snapshots());
    let (done, _) = handle.shutdown_on(&runtime);
    drive(done);

    config.model = "mock-b".into();
    let mut resumed = drive(SessionHandle::resume_from_store(&runtime, config, store, "chat-1")).expect("resume");
    match next_event(&mut resumed) {
        Some(SessionEvent::Resumed { session_id, .. }) => assert_eq!(session_id, "chat-1"),
        other => panic!("expected Resumed, got {other:?}"),
    }
    assert_eq!(resumed.session().id(), "chat-1");
}

#[test]
fn scripted_build_turn_matches_the_fixture_and_reduces() {
    let runtime = DesktopRuntime::start().unwrap();
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("note.txt"), b"alpha\n").unwrap();
    let tag = note_tag();
    let patch = format!("[note.txt#{tag}]\nPUT 1.=1:\n+beta\n");
    let edit_args = serde_json::to_string(&serde_json::json!({"input": patch})).unwrap();
    let scripts = vec![
        Script::new()
            .text(TURN_READ)
            .call(READ_CALL, "read", r#"{"path":"note.txt"}"#)
            .stop(StopReason::ToolUse),
        Script::new()
            .text(TURN_RUN)
            .call(RUN_CALL, "run", &format!(r#"{{"cmd":"{RUN_COMMAND}"}}"#))
            .stop(StopReason::ToolUse),
        Script::new()
            .text(TURN_EDIT)
            .call(EDIT_CALL, "edit", &edit_args)
            .stop(StopReason::ToolUse),
        Script::new().text(TURN_DONE).stop(StopReason::EndTurn),
    ];
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut host = config(directory.path(), provider);
    host.approve_commands = true;
    let mut handle = drive(SessionHandle::open(&runtime, host, SessionOptions::default())).expect("open");
    handle.session().prompt(BUILD_TURN_PROMPT).unwrap();

    let mut live = Vec::new();
    loop {
        let event = next_event(&mut handle).expect("stream stayed open");
        let finished = matches!(
            event,
            SessionEvent::Agent {
                event: AgentEvent::Finished(_),
                ..
            }
        );
        if let SessionEvent::ApprovalRequested(request) = &event {
            assert_eq!(request.call_id, RUN_CALL);
            assert_eq!(request.command, RUN_COMMAND);
            handle
                .session()
                .respond_approval(request.run, request.id, ApprovalDecision::Allow)
                .unwrap();
        }
        live.push(event);
        if finished {
            break;
        }
    }

    let mut labels = canonical_shape(&live);
    let previews = labels.iter().filter(|label| label.starts_with("preview ")).count();
    assert!(previews >= 1, "edit streamed no preview: {labels:?}");
    labels.retain(|label| !label.starts_with("preview "));
    let resolutions: Vec<_> = live
        .iter()
        .filter_map(|event| match event {
            SessionEvent::PatchResolved { resolution, .. } => Some(resolution),
            _ => None,
        })
        .collect();
    assert!(resolutions.len() >= 2, "header and op resolutions: {resolutions:?}");
    assert_eq!(resolutions[0].target.state, mc_runtime::TargetState::Current);
    assert!(matches!(
        &resolutions[1].lines,
        Some(mc_runtime::LineTarget::Range { text, .. }) if text == &["alpha".to_owned()]
    ));
    labels.retain(|label| !label.starts_with("patch-target "));
    assert_eq!(labels, shape(&build_turn()), "live events diverged from the fixture");
    let body = std::fs::read_to_string(directory.path().join("note.txt")).unwrap();
    assert!(body.contains("beta"), "{body}");

    let mut view = ChatView::new("mock-a");
    view.push_prompt(BUILD_TURN_PROMPT);
    apply_all(&mut view, &live);
    assert_eq!(view.tool(RUN_CALL).unwrap().exit_code, Some(0));
    assert_eq!(view.tool(RUN_CALL).unwrap().command_state, Some(CommandState::Exited));
    assert!(view.tool(RUN_CALL).unwrap().elapsed.is_some());
    assert_eq!(view.tool(RUN_CALL).unwrap().state, ToolRowState::Succeeded);
    assert_eq!(view.tool(EDIT_CALL).unwrap().state, ToolRowState::Succeeded);
    let edit_preview = view.tool(EDIT_CALL).unwrap().preview.as_ref().unwrap();
    assert_eq!(edit_preview.path.as_deref(), Some("note.txt"));
    assert!(view.tool(READ_CALL).unwrap().preview.is_none());
    assert_eq!(
        view.approval(APPROVAL_ID).unwrap().outcome,
        Some(ApprovalOutcome::Allowed)
    );
    assert!(view.rows.iter().any(|row| matches!(
        row,
        DisplayRow::Outcome {
            reason: FinishReason::Done,
            ..
        }
    )));

    let (done, _) = handle.shutdown_on(&runtime);
    drive(done);
}

#[test]
fn reducer_projects_the_fixture_and_the_other_session_events() {
    let mut view = ChatView::new("mock-a");
    view.push_prompt("");
    assert!(view.rows.is_empty());
    view.push_prompt(BUILD_TURN_PROMPT);
    apply_all(&mut view, &build_turn());

    assert_eq!(
        view.rows.iter().find_map(|row| match row {
            DisplayRow::User {
                text,
                kind: UserKind::Prompt,
            } => Some(text.as_str()),
            _ => None,
        }),
        Some(BUILD_TURN_PROMPT)
    );
    let assistants: Vec<_> = view
        .rows
        .iter()
        .filter_map(|row| match row {
            DisplayRow::Assistant { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(assistants, [TURN_READ, TURN_RUN, TURN_EDIT, TURN_DONE]);
    assert_eq!(view.tool(READ_CALL).unwrap().state, ToolRowState::Succeeded);
    assert!(view.tool(READ_CALL).unwrap().exit_code.is_none());
    let run = view.tool(RUN_CALL).unwrap();
    assert_eq!(run.state, ToolRowState::Succeeded);
    assert_eq!(run.exit_code, Some(0));
    assert_eq!(run.elapsed, Some(Duration::from_millis(1)));
    assert_eq!(run.command_state, Some(CommandState::Exited));
    assert!(run.arguments.contains(RUN_COMMAND));
    assert_eq!(view.tool(EDIT_CALL).unwrap().name, "edit");
    let approval = view.approval(APPROVAL_ID).unwrap();
    assert_eq!(approval.call_id, RUN_CALL);
    assert_eq!(approval.command, RUN_COMMAND);
    assert_eq!(approval.cwd, PathBuf::from("."));
    assert_eq!(approval.outcome, Some(ApprovalOutcome::Allowed));
    assert_eq!(view.approvals_for_call(RUN_CALL).count(), 1);
    assert_eq!(view.active_run, None);
    assert_eq!(view.run_state, Some(RunState::Finished));
    assert_eq!(view.turns, 4);
    assert!(!view.closed);

    assert_eq!(view.changes.len(), 1);
    assert_eq!(view.changes_call.as_deref(), Some(EDIT_CALL));
    assert_eq!(view.changes_run, Some(1));
    apply(
        &mut view,
        &SessionEvent::ChangesUpdated {
            run: 0,
            call_id: EDIT_CALL.into(),
            changes: Vec::new(),
        },
    );
    assert!(view.changes.is_empty(), "a later projection replaces the list");
    assert_eq!(view.changes_run, Some(0));

    view.note_title("chat-1", "");
    assert!(view.title.is_none());
    apply(
        &mut view,
        &SessionEvent::ChatTitled {
            chat_id: "chat-1".into(),
            title: String::new(),
        },
    );
    assert!(view.title.is_none());
    apply(
        &mut view,
        &SessionEvent::ChatTitled {
            chat_id: "chat-1".into(),
            title: "Update note".into(),
        },
    );
    assert_eq!(view.title.as_deref(), Some("Update note"));
    assert_eq!(view.titled_chat.as_deref(), Some("chat-1"));

    apply(
        &mut view,
        &SessionEvent::QueueChanged {
            items: vec![QueuedPrompt {
                id: 3,
                text: "later".into(),
                inputs: Vec::new(),
            }],
            held: true,
        },
    );
    assert!(view.queue_held);
    assert_eq!(view.queue.len(), 1);
    assert!(
        view.queue[0].inputs.is_empty(),
        "text-only queue rows carry no attachments"
    );
    apply(
        &mut view,
        &SessionEvent::QueueChanged {
            items: vec![QueuedPrompt {
                id: 4,
                text: "[file: note.txt]".into(),
                inputs: vec![mc_runtime::QueuedInput::File {
                    path: "note.txt".into(),
                }],
            }],
            held: true,
        },
    );
    assert_eq!(view.queue.len(), 1);
    assert!(matches!(
        &view.queue[0].inputs[..],
        [mc_runtime::QueuedInput::File { path }] if path == "note.txt"
    ));
    apply(
        &mut view,
        &SessionEvent::QueueRejected {
            id: 4,
            message: "invalid attachment: gone".into(),
        },
    );
    assert_eq!(view.queue_rejected, vec![(4, "invalid attachment: gone".into())]);
    apply(&mut view, &SessionEvent::QueuedPromptStarted { id: 3, run: 2 });
    assert_eq!(view.queue_started, Some((3 as QueueId, 2)));
    apply(&mut view, &SessionEvent::ModeChanged(Mode::Plan));
    apply(&mut view, &SessionEvent::ModelChanged { model: "mock-b".into() });
    assert_eq!(view.mode, Mode::Plan);
    assert_eq!(view.model, "mock-b");
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::UserMessage {
                text: "use beta".into(),
                kind: InjectKind::Steer,
            },
        },
    );
    assert!(view.rows.iter().any(|row| matches!(
        row,
        DisplayRow::User {
            kind: UserKind::Steer,
            text
        } if text == "use beta"
    )));
    apply(
        &mut view,
        &SessionEvent::SteerUndelivered {
            run: 1,
            text: "restore me".into(),
        },
    );
    assert_eq!(view.undelivered, ["restore me"]);
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::TextDelta(" more".into()),
        },
    );
    assert!(view.rows.iter().any(|row| matches!(
        row,
        DisplayRow::Assistant { text, .. } if text == "Done. more"
    )));

    let mut failed = ChatView::new("mock-a");
    apply(
        &mut failed,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::ToolResult {
                id: "d1".into(),
                name: "run".into(),
                text: "denied".into(),
                is_error: true,
                origin: mc_agent::ResultOrigin::Tool,
                command: Some(mc_agent::CommandResult::denied(Duration::ZERO)),
                tokens: Some(mc_agent::ToolTokens {
                    call: mc_agent::TokenCount::Known(7),
                    result: mc_agent::TokenCount::Unknown,
                }),
            },
        },
    );
    let denied = failed.tool("d1").unwrap();
    assert_eq!(
        denied.tokens.map(|tokens| (tokens.call, tokens.result)),
        Some((mc_agent::TokenCount::Known(7), mc_agent::TokenCount::Unknown))
    );
    assert_eq!(denied.state, ToolRowState::Failed);
    assert_eq!(denied.command_state, Some(CommandState::Denied));
    assert_eq!(denied.exit_code, None);
    assert_eq!(denied.elapsed, Some(Duration::ZERO));

    apply(
        &mut failed,
        &SessionEvent::ApprovalResolved {
            run: 1,
            id: 9,
            outcome: ApprovalOutcome::Cancelled,
        },
    );
    assert_eq!(failed.approval(9).unwrap().outcome, Some(ApprovalOutcome::Cancelled));
    apply(&mut failed, &SessionEvent::Closed);
    assert!(failed.closed);
    assert_eq!(failed.active_run, None);
}

#[test]
fn question_prompts_stay_attached_until_they_are_resolved() {
    let mut view = ChatView::new("mock-a");
    let questions = vec![
        Question {
            text: "Keep the wrapper?".into(),
            options: vec!["yes".into(), "no".into()],
        },
        Question {
            text: "New name?".into(),
            options: Vec::new(),
        },
    ];
    apply(
        &mut view,
        &SessionEvent::QuestionAsked {
            run: 1,
            id: QuestionId(7),
            call_id: "c1".into(),
            questions: questions.clone(),
        },
    );
    apply(
        &mut view,
        &SessionEvent::RunState {
            run: 1,
            state: RunState::AwaitingInput,
        },
    );
    let prompt = view.question(QuestionId(7)).unwrap();
    assert_eq!(prompt.call_id, "c1");
    assert_eq!(prompt.run, 1);
    assert_eq!(prompt.questions, questions);
    assert_eq!(prompt.outcome, None);
    assert_eq!(view.questions_for_call("c1").count(), 1);
    assert_eq!(view.run_state, Some(RunState::AwaitingInput));

    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::UserMessage {
                text: "keep going".into(),
                kind: InjectKind::Steer,
            },
        },
    );
    assert_eq!(
        view.question(QuestionId(7)).unwrap().outcome,
        None,
        "a steer leaves the question pending"
    );

    apply(
        &mut view,
        &SessionEvent::QuestionResolved {
            run: 1,
            id: QuestionId(7),
            outcome: QuestionOutcome::Answered,
        },
    );
    assert_eq!(
        view.question(QuestionId(7)).unwrap().outcome,
        Some(QuestionOutcome::Answered)
    );
    assert_eq!(view.question(QuestionId(7)).unwrap().call_id, "c1");
}

#[test]
fn checklist_changed_replaces_the_header_list() {
    let mut view = ChatView::new("mock-a");
    let mut item = mc_runtime::ChecklistItem::new(mc_runtime::ItemId(1), "parse");
    item.status = mc_runtime::ChecklistStatus::InProgress;
    apply(
        &mut view,
        &SessionEvent::ChecklistChanged {
            revision: 4,
            items: vec![item.clone()],
        },
    );
    assert_eq!(view.checklist_revision, 4);
    assert_eq!(view.checklist, vec![item]);

    let replacement = mc_runtime::ChecklistItem::new(mc_runtime::ItemId(2), "later");
    apply(
        &mut view,
        &SessionEvent::ChecklistChanged {
            revision: 5,
            items: vec![replacement.clone()],
        },
    );
    assert_eq!(view.checklist_revision, 5);
    assert_eq!(view.checklist, vec![replacement]);
}

#[test]
fn tool_row_keeps_the_latest_edit_preview() {
    use mc_agent::{PatchEvent, TagRef};
    use mc_patch::{ParseError, ParseErrorKind, Span};

    fn section(path: &str, tag: TagRef) -> PatchEvent {
        PatchEvent::SectionStart {
            path: path.to_owned(),
            tag,
            span: Span::default(),
        }
    }

    let mut view = ChatView::new("mock-a");
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::ToolStarted {
                id: "e1".into(),
                name: "edit".into(),
            },
        },
    );
    let start = section("src/a.py", TagRef::New);
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::PatchPreview {
                id: "e1".into(),
                event: start.clone(),
            },
        },
    );
    let preview = view.tool("e1").unwrap().preview.clone().unwrap();
    assert_eq!(preview.path.as_deref(), Some("src/a.py"));
    assert_eq!(preview.tag, Some(TagRef::New));
    assert_eq!(preview.event, start);

    let row = PatchEvent::BodyRow {
        text: "hi".into(),
        span: Span::default(),
    };
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::PatchPreview {
                id: "e1".into(),
                event: row.clone(),
            },
        },
    );
    let preview = view.tool("e1").unwrap().preview.clone().unwrap();
    assert_eq!(preview.path.as_deref(), Some("src/a.py"));
    assert_eq!(preview.tag, Some(TagRef::New));
    assert_eq!(preview.event, row);

    let next = section("src/b.rs", TagRef::Placeholder("00FF".into()));
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::PatchPreview {
                id: "e1".into(),
                event: next.clone(),
            },
        },
    );
    let err = PatchEvent::Error {
        error: ParseError {
            kind: ParseErrorKind::Unexpected,
            message: "nope".into(),
            span: Span::default(),
        },
    };
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::PatchPreview {
                id: "e1".into(),
                event: err.clone(),
            },
        },
    );
    let preview = view.tool("e1").unwrap().preview.clone().unwrap();
    assert_eq!(preview.path.as_deref(), Some("src/b.rs"));
    assert_eq!(preview.tag, Some(TagRef::Placeholder("00FF".into())));
    assert_eq!(preview.event, err);

    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::ToolStarted {
                id: "e2".into(),
                name: "read".into(),
            },
        },
    );
    assert!(view.tool("e2").unwrap().preview.is_none());
    assert_eq!(&view.tool("e1").unwrap().preview.as_ref().unwrap().event, &err);
}

#[test]
fn resolution_attaches_to_the_preview_and_resets_per_section() {
    use mc_agent::{PatchEvent, TagRef};
    use mc_core::Tag;
    use mc_patch::Span;
    use mc_runtime::{LineTarget, PatchResolution, SectionTarget, TargetState};

    fn target(path: &str, state: TargetState) -> SectionTarget {
        SectionTarget {
            path: path.to_owned(),
            key: Some(path.to_owned()),
            tag: Tag(0xA1B2),
            version: Some(3),
            line_count: Some(10),
            state,
        }
    }
    fn header(path: &str) -> SessionEvent {
        SessionEvent::Agent {
            run: 1,
            event: AgentEvent::PatchPreview {
                id: "e1".into(),
                event: PatchEvent::SectionStart {
                    path: path.to_owned(),
                    tag: TagRef::Hex(Tag(0xA1B2)),
                    span: Span::default(),
                },
            },
        }
    }
    fn resolved(path: &str, state: TargetState, lines: Option<LineTarget>) -> SessionEvent {
        SessionEvent::PatchResolved {
            run: 1,
            call_id: "e1".into(),
            resolution: PatchResolution {
                target: target(path, state),
                lines,
            },
        }
    }

    let mut view = ChatView::new("mock-a");
    // Resolution before any preview row content is ignored, not a panic.
    apply(&mut view, &resolved("a.rs", TargetState::Current, None));
    assert!(view.tool("e1").is_none_or(|row| row.preview.is_none()));

    apply(&mut view, &header("a.rs"));
    apply(&mut view, &resolved("a.rs", TargetState::Current, None));
    let lines = LineTarget::Range {
        start: 2,
        end: 2,
        text: vec!["two".into()],
        truncated: false,
    };
    apply(&mut view, &resolved("a.rs", TargetState::Current, Some(lines.clone())));
    let preview = view.tool("e1").unwrap().preview.clone().unwrap();
    assert_eq!(preview.target.as_ref().unwrap().state, TargetState::Current);
    assert_eq!(preview.ops, vec![lines]);

    // A late record for a section the row already left is dropped.
    apply(&mut view, &header("b.rs"));
    apply(
        &mut view,
        &resolved("a.rs", TargetState::Current, Some(LineTarget::Gap { after: 1 })),
    );
    let preview = view.tool("e1").unwrap().preview.clone().unwrap();
    assert!(preview.target.is_none());
    assert!(preview.ops.is_empty());

    apply(
        &mut view,
        &resolved(
            "b.rs",
            TargetState::Stale {
                current: Some(Tag(0x0001)),
            },
            None,
        ),
    );
    let preview = view.tool("e1").unwrap().preview.clone().unwrap();
    assert_eq!(
        preview.target.unwrap().state,
        TargetState::Stale {
            current: Some(Tag(0x0001))
        }
    );
}

#[test]
fn bridge_futures_are_send() {
    fn assert_send<T: Send>() {}
    assert_send::<mc_runtime::BridgeFuture<Result<SessionHandle, String>>>();
    assert_send::<mc_runtime::BridgeFuture<Result<SessionHandle, ResumeError>>>();
}
