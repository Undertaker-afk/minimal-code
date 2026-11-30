//! Offline coverage of the conversation controls (PLAN.md §22.1.2 item 6): explicit run state, steer, the follow-up
//! queue, snapshots and resume. Scripted provider, real workspace, no network. A `run` call that waits for approval
//! holds a run open deterministically; it is always denied, so no shell command ever executes.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent, Entry, FinishReason, InjectKind,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{
    ApprovalDecision, ApprovalRequest, HostConfig, INTERRUPTED_BY_RESTART, MemorySnapshotStore, Mode, QueuedPrompt,
    ResumeError, RunId, RunState, SNAPSHOT_VERSION, Session, SessionError, SessionEvent, SessionEvents, SessionOptions,
    SessionSnapshot, SessionSnapshotStore, SnapshotError,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n[models.mock-b]\nprovider = \"prov-b\"\n";
const WAIT: Duration = Duration::from_secs(20);

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("one.txt"), "first file text\n").unwrap();
    std::fs::write(dir.path().join("two.txt"), "second file text\n").unwrap();
    dir
}

fn config(root: &Path, provider: &Arc<ScriptedProvider>) -> HostConfig {
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    config.approve_commands = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    config
}

fn scripted(scripts: Vec<Script>) -> Arc<ScriptedProvider> {
    ScriptedProvider::new(scripts.into_iter().map(Script::build).collect())
}

struct Live {
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
}

fn open(rt: &Runtime, root: &Path, scripts: Vec<Script>, options: SessionOptions) -> Live {
    let provider = scripted(scripts);
    let (session, events) = rt
        .block_on(Session::open_with(
            config(root, &provider),
            rt.handle().clone(),
            options,
        ))
        .unwrap();
    Live {
        session,
        events,
        provider,
    }
}

impl Live {
    /// Polls like a UI tick until `pred` matches; returns everything seen, the match last.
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

    /// Waits for run `run`'s `Finished`.
    fn finish(&mut self, run: RunId) -> (Vec<SessionEvent>, FinishReason) {
        let seen =
            self.until(|e| matches!(e, SessionEvent::Agent { run: r, event: AgentEvent::Finished(_) } if *r == run));
        let Some(SessionEvent::Agent {
            event: AgentEvent::Finished(summary),
            ..
        }) = seen.last().cloned()
        else {
            unreachable!()
        };
        (seen, summary.reason)
    }

    fn approval(&mut self) -> ApprovalRequest {
        let seen = self.until(|e| matches!(e, SessionEvent::ApprovalRequested(_)));
        match seen.last() {
            Some(SessionEvent::ApprovalRequested(request)) => request.clone(),
            _ => unreachable!(),
        }
    }

    fn deny(&self, request: &ApprovalRequest) {
        self.session
            .respond_approval(request.run, request.id, ApprovalDecision::Deny)
            .unwrap();
    }

    /// Everything that arrives within `quiet`.
    fn stays_quiet(&mut self, quiet: Duration) -> Vec<SessionEvent> {
        std::thread::sleep(quiet);
        self.events.drain()
    }
}

/// A run that blocks on an approval until the test answers it.
fn blocker(id: &str) -> Script {
    Script::new()
        .call(id, "run", r#"{"cmd":"echo blocked"}"#)
        .stop(StopReason::ToolUse)
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
}

fn read(id: &str, path: &str) -> Script {
    Script::new()
        .call(id, "read", &format!(r#"{{"path":"{path}"}}"#))
        .stop(StopReason::ToolUse)
}

fn states(events: &[SessionEvent], run: RunId) -> Vec<RunState> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::RunState { run: r, state } if *r == run => Some(*state),
            _ => None,
        })
        .collect()
}

fn started(events: &[SessionEvent]) -> Vec<(u64, RunId)> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::QueuedPromptStarted { id, run } => Some((*id, *run)),
            _ => None,
        })
        .collect()
}

fn ids(items: &[QueuedPrompt]) -> Vec<u64> {
    items.iter().map(|q| q.id).collect()
}

/// The messages of request `request` after the previous request's, i.e. what this request added.
fn last_user_text(provider: &ScriptedProvider, request: usize) -> String {
    let requests = provider.requests();
    let before = if request == 0 {
        0
    } else {
        requests[request - 1].messages.len()
    };
    format!("{:?}", &requests[request].messages[before..])
}

// ---- run state ----------------------------------------------------------------------------------------------------

#[test]
fn run_state_is_explicit_and_ends_before_finished() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![read("c1", "one.txt"), done("read it")],
        SessionOptions::default(),
    );
    assert_eq!(h.session.info().run_state, None, "idle");
    let run = h.session.prompt("read one.txt").unwrap();
    // A scripted run can finish before this check on a slow CI runner; the event order below is the real assertion.
    let state = h.session.info().run_state;
    assert!(matches!(state, Some(RunState::Running) | None), "{state:?}");
    let (events, reason) = h.finish(run);
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(events[0], SessionEvent::RunStarted { run });
    assert_eq!(
        events[1],
        SessionEvent::RunState {
            run,
            state: RunState::Running
        }
    );
    assert_eq!(
        events[events.len() - 2],
        SessionEvent::RunState {
            run,
            state: RunState::Finished
        }
    );
    assert_eq!(states(&events, run), [RunState::Running, RunState::Finished]);
    let info = h.session.info();
    assert_eq!((info.running, info.run_state), (None, None));
    rt.block_on(h.session.shutdown());
}

#[test]
fn approvals_move_the_run_to_awaiting_and_back() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![blocker("r1"), done("ok")],
        SessionOptions::default(),
    );
    let run = h.session.prompt("run it").unwrap();
    let request = h.approval();
    let seen = h.until(|e| {
        matches!(
            e,
            SessionEvent::RunState {
                state: RunState::AwaitingApproval,
                ..
            }
        )
    });
    assert!(!seen.is_empty());
    assert_eq!(h.session.info().run_state, Some(RunState::AwaitingApproval));
    h.deny(&request);
    let (events, _) = h.finish(run);
    assert_eq!(states(&events, run), [RunState::Running, RunState::Finished]);
    rt.block_on(h.session.shutdown());
}

#[test]
fn cancel_while_awaiting_approval_goes_through_cancelling_only() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(&rt, dir.path(), vec![blocker("r1")], SessionOptions::default());
    let run = h.session.prompt("run it").unwrap();
    let mut events = h.until(|e| matches!(e, SessionEvent::ApprovalRequested(_)));
    assert_eq!(h.session.try_cancel(), Ok(run));
    let (tail, reason) = h.finish(run);
    events.extend(tail);
    assert_eq!(reason, FinishReason::Interrupted);
    assert_eq!(
        states(&events, run),
        [
            RunState::Running,
            RunState::AwaitingApproval,
            RunState::Cancelling,
            RunState::Cancelled
        ]
    );
    rt.block_on(h.session.shutdown());
}

#[test]
fn illegal_transitions_return_typed_errors_and_change_nothing() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![Script::new().text("slow").hang()],
        SessionOptions::default(),
    );
    assert_eq!(h.session.steer("hint"), Err(SessionError::NotRunning));
    assert_eq!(h.session.try_cancel(), Err(SessionError::NotRunning));
    assert!(!h.session.cancel());
    assert_eq!(h.session.steer("   "), Err(SessionError::EmptyInput));
    assert_eq!(h.session.queue(""), Err(SessionError::EmptyInput));

    let run = h.session.prompt("go").unwrap();
    h.until(|e| {
        matches!(
            e,
            SessionEvent::Agent {
                event: AgentEvent::TextDelta(_),
                ..
            }
        )
    });
    assert_eq!(h.session.try_cancel(), Ok(run));
    // The scripted run honours the cancel at once, so on a fast machine it may already be finished by the time
    // each check below runs. Each check therefore accepts "the run already ended" (`NotRunning` / idle) and
    // otherwise asserts the typed Cancelling-window answer.
    match h.session.try_cancel() {
        Err(SessionError::NotRunning) => {}
        other => assert_eq!(
            other,
            Err(SessionError::InvalidTransition {
                from: RunState::Cancelling,
                to: RunState::Cancelling
            })
        ),
    }
    match h.session.steer("too late") {
        Err(SessionError::NotRunning) => {}
        other => assert_eq!(other, Err(SessionError::Cancelling)),
    }
    let state = h.session.info().run_state;
    assert!(
        matches!(state, None | Some(RunState::Cancelling) | Some(RunState::Cancelled)),
        "unexpected state after cancel: {state:?}"
    );
    let (events, reason) = h.finish(run);
    assert_eq!(reason, FinishReason::Interrupted);
    assert_eq!(states(&events, run).last(), Some(&RunState::Cancelled));
    assert_eq!(h.session.try_cancel(), Err(SessionError::NotRunning));

    rt.block_on(h.session.shutdown());
    assert_eq!(h.session.steer("x"), Err(SessionError::Closed));
    assert_eq!(h.session.queue("x"), Err(SessionError::Closed));
    assert_eq!(h.session.move_queued(1, 0), Err(SessionError::Closed));
    assert_eq!(h.session.remove_queued(1), Err(SessionError::Closed));
    assert_eq!(h.session.hold_queue(), Err(SessionError::Closed));
    assert_eq!(h.session.release_queue(), Err(SessionError::Closed));
    assert!(h.session.clear_queue().is_empty());
}

// ---- steer --------------------------------------------------------------------------------------------------------

#[test]
fn steer_mid_run_is_delivered_with_the_next_tool_results() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let slow_read = Script::new()
        .text("looking")
        .delay(Duration::from_millis(200))
        .call("c1", "read", r#"{"path":"one.txt"}"#)
        .stop(StopReason::ToolUse);
    let mut h = open(&rt, dir.path(), vec![slow_read, done("ok")], SessionOptions::default());
    let run = h.session.prompt("read one.txt").unwrap();
    // Right after the prompt: the agent loop may not have begun yet; the steer must still arrive.
    assert_eq!(h.session.steer("focus on the first line"), Ok(run));
    let (events, reason) = h.finish(run);
    assert_eq!(reason, FinishReason::Done);
    let delivered: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Agent {
                event: AgentEvent::UserMessage { text, kind },
                ..
            } => Some((text.clone(), *kind)),
            _ => None,
        })
        .collect();
    assert_eq!(delivered, [("focus on the first line".to_owned(), InjectKind::Steer)]);
    // No extra turn: two requests, the second carries the tool result and the steer note together.
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 2);
    let second = last_user_text(&h.provider, 1);
    assert!(
        second.contains("first file text") && second.contains("focus on the first line"),
        "{second}"
    );
    rt.block_on(h.session.shutdown());
}

#[test]
fn steer_while_awaiting_approval_waits_for_the_tool_then_arrives() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![blocker("r1"), done("ok")],
        SessionOptions::default(),
    );
    let run = h.session.prompt("run it").unwrap();
    let request = h.approval();
    h.until(|e| {
        matches!(
            e,
            SessionEvent::RunState {
                state: RunState::AwaitingApproval,
                ..
            }
        )
    });
    assert_eq!(h.session.steer("skip the command"), Ok(run));
    assert_eq!(
        h.session.info().run_state,
        Some(RunState::AwaitingApproval),
        "steering does not release the approval"
    );
    // Agent events are forwarded by the run task, so a late `ToolRunning` may still arrive; nothing else may.
    let quiet = h.stays_quiet(Duration::from_millis(50));
    assert!(
        quiet.iter().all(|e| matches!(
            e,
            SessionEvent::Agent {
                event: AgentEvent::ToolStarted { .. }
                    | AgentEvent::ToolArgsDelta { .. }
                    | AgentEvent::ToolRunning { .. },
                ..
            }
        )),
        "nothing moves until the answer: {quiet:?}"
    );
    h.deny(&request);
    let (events, reason) = h.finish(run);
    assert_eq!(reason, FinishReason::Done);
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::Agent { event: AgentEvent::UserMessage { text, kind: InjectKind::Steer }, .. }
            if text == "skip the command"
    )));
    let second = last_user_text(&h.provider, 1);
    assert!(
        second.contains("needs user approval") && second.contains("skip the command"),
        "{second}"
    );
    rt.block_on(h.session.shutdown());
}

// ---- queue --------------------------------------------------------------------------------------------------------

#[test]
fn queued_follow_ups_start_in_order_after_reordering_and_removal() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![blocker("r1"), done("first"), done("C"), done("A")],
        SessionOptions::default(),
    );
    let run = h.session.prompt("run it").unwrap();
    let request = h.approval();
    let a = h.session.queue("follow-up A").unwrap();
    let b = h.session.queue("follow-up B").unwrap();
    let c = h.session.queue("follow-up C").unwrap();
    assert_eq!((a, b, c), (1, 2, 3));
    h.session.move_queued(c, 0).unwrap();
    assert_eq!(ids(&h.session.queued()), [c, a, b]);
    assert_eq!(h.session.remove_queued(b).unwrap().text, "follow-up B");
    assert_eq!(ids(&h.session.queued()), [c, a]);
    assert_eq!(h.session.move_queued(99, 0), Err(SessionError::QueueItemNotFound(99)));
    assert_eq!(
        h.session.move_queued(a, 2),
        Err(SessionError::QueueIndexOutOfRange { index: 2, len: 2 })
    );
    assert_eq!(h.session.remove_queued(b), Err(SessionError::QueueItemNotFound(b)));
    assert_eq!(ids(&h.session.queued()), [c, a], "rejected calls change nothing");
    assert_eq!(h.session.prompt("not now"), Err(SessionError::Busy));
    let changes = h.events.drain();
    assert!(
        changes
            .iter()
            .any(|e| matches!(e, SessionEvent::QueueChanged { items, held: false } if ids(items) == [c, a]))
    );

    h.deny(&request);
    let mut events = h.finish(run).0;
    events.extend(h.finish(run + 1).0);
    events.extend(h.finish(run + 2).0);
    assert_eq!(started(&events), [(c, run + 1), (a, run + 2)]);
    let finished_first = events
        .iter()
        .position(|e| matches!(e, SessionEvent::Agent { run: r, event: AgentEvent::Finished(_) } if *r == run))
        .unwrap();
    let next_started = events
        .iter()
        .position(|e| matches!(e, SessionEvent::RunStarted { run: r } if *r == run + 1))
        .unwrap();
    assert!(
        finished_first < next_started,
        "a follow-up starts only after the run finished"
    );
    assert!(last_user_text(&h.provider, 2).contains("follow-up C"));
    assert!(last_user_text(&h.provider, 3).contains("follow-up A"));
    let info = h.session.info();
    assert_eq!((info.queued, info.running), (0, None));
    rt.block_on(h.session.shutdown());
}

#[test]
fn queue_while_idle_starts_at_once() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(&rt, dir.path(), vec![done("hi")], SessionOptions::default());
    let id = h.session.queue("hello").unwrap();
    let (events, reason) = h.finish(1);
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(started(&events), [(id, 1)]);
    rt.block_on(h.session.shutdown());
}

#[test]
fn cancel_with_queued_items_holds_them_until_released() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![blocker("r1"), done("X"), done("Y")],
        SessionOptions::default(),
    );
    let run = h.session.prompt("run it").unwrap();
    h.approval();
    let x = h.session.queue("follow-up X").unwrap();
    let y = h.session.queue("follow-up Y").unwrap();
    assert_eq!(h.session.try_cancel(), Ok(run));
    let (events, reason) = h.finish(run);
    assert_eq!(reason, FinishReason::Interrupted);
    let tail = h.until(|e| matches!(e, SessionEvent::QueueChanged { held: true, .. }));
    assert!(started(&events).is_empty() && started(&tail).is_empty());
    let quiet = h.stays_quiet(Duration::from_millis(100));
    assert!(
        quiet.iter().all(|e| !matches!(e, SessionEvent::RunStarted { .. })),
        "held: nothing starts {quiet:?}"
    );
    let info = h.session.info();
    assert!(info.queue_held && info.running.is_none());
    assert_eq!(ids(&h.session.queued()), [x, y], "cancel keeps the queued items");

    assert_eq!(h.session.release_queue(), Ok(Some(run + 1)));
    let mut events = h.finish(run + 1).0;
    events.extend(h.finish(run + 2).0);
    assert_eq!(started(&events), [(x, run + 1), (y, run + 2)]);
    assert!(!h.session.info().queue_held);
    rt.block_on(h.session.shutdown());
}

#[test]
fn a_failed_run_holds_the_queue_and_clear_empties_it() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![blocker("r1"), Script::new().fail("provider down")],
        SessionOptions::default(),
    );
    let run = h.session.prompt("run it").unwrap();
    let request = h.approval();
    let q = h.session.queue("later").unwrap();
    h.deny(&request);
    let (events, reason) = h.finish(run);
    assert!(matches!(reason, FinishReason::Error(_)), "{reason:?}");
    assert_eq!(states(&events, run).last(), Some(&RunState::Failed));
    h.until(|e| matches!(e, SessionEvent::QueueChanged { held: true, .. }));
    let snapshot = h.session.snapshot();
    assert_eq!(snapshot.runs[0].state, RunState::Failed);
    assert!(snapshot.runs[0].detail.as_deref().unwrap().contains("provider down"));
    assert_eq!(
        h.session.clear_queue(),
        [QueuedPrompt {
            id: q,
            text: "later".into(),
            inputs: Vec::new(),
        }]
    );
    assert_eq!(h.session.release_queue(), Ok(None), "nothing left to start");
    rt.block_on(h.session.shutdown());
}

#[test]
fn hold_queue_stops_auto_start() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let mut h = open(
        &rt,
        dir.path(),
        vec![blocker("r1"), done("ok"), done("later")],
        SessionOptions::default(),
    );
    let run = h.session.prompt("run it").unwrap();
    let request = h.approval();
    h.session.queue("later").unwrap();
    h.session.hold_queue().unwrap();
    h.deny(&request);
    assert_eq!(h.finish(run).1, FinishReason::Done);
    let quiet = h.stays_quiet(Duration::from_millis(100));
    assert!(quiet.iter().all(|e| !matches!(e, SessionEvent::RunStarted { .. })));
    // A prompt still runs while the queue is held, and the queue stays held.
    let next = h.session.prompt("direct").unwrap();
    assert_eq!(h.finish(next).1, FinishReason::Done);
    assert!(h.session.info().queue_held);
    assert_eq!(h.session.queued().len(), 1);
    rt.block_on(h.session.shutdown());
}

// ---- snapshots and resume -----------------------------------------------------------------------------------------

#[test]
fn resume_continues_with_stable_session_run_and_turn_ids() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let store = Arc::new(MemorySnapshotStore::new());
    let options = SessionOptions {
        id: Some("chat-1".into()),
        store: Some(store.clone()),
        title_generator: None,
    };
    let mut first = open(&rt, dir.path(), vec![read("c1", "one.txt"), done("read one")], options);
    assert_eq!(first.session.id(), "chat-1");
    let run = first.session.prompt("read one.txt").unwrap();
    assert_eq!(first.finish(run).1, FinishReason::Done);
    first.session.set_mode(Mode::Plan).unwrap();
    rt.block_on(first.session.shutdown());

    let saved = store.load_snapshot("chat-1").unwrap().unwrap();
    assert_eq!(saved.version, SNAPSHOT_VERSION);
    assert_eq!((saved.last_run, saved.turns, saved.mode), (1, 2, Mode::Plan));
    assert_eq!(saved.runs.len(), 1);
    assert_eq!(saved.runs[0].state, RunState::Finished);
    let coords: Vec<(u64, RunId, u32)> = saved.transcript.iter().map(|r| (r.seq, r.run, r.turn)).collect();
    assert_eq!(coords, [(0, 1, 1), (1, 1, 1), (2, 1, 1), (3, 1, 2)]);
    assert_eq!(saved.transcript[0].entry, Entry::User("read one.txt".into()));

    let provider = scripted(vec![read("c2", "two.txt"), done("read two")]);
    let (session, events) = rt
        .block_on(Session::resume_from_store(
            config(dir.path(), &provider),
            rt.handle().clone(),
            store.clone(),
            "chat-1",
        ))
        .unwrap();
    let mut second = Live {
        session,
        events,
        provider,
    };
    let resumed = second.until(|e| matches!(e, SessionEvent::Resumed { .. }));
    assert_eq!(
        resumed.last(),
        Some(&SessionEvent::Resumed {
            session_id: "chat-1".into(),
            last_run: 1,
            turns: 2
        })
    );
    let info = second.session.info();
    assert_eq!(
        (info.session_id.as_str(), info.turns, info.mode),
        ("chat-1", 2, Mode::Plan)
    );
    second.session.set_mode(Mode::Build).unwrap();
    let run = second.session.prompt("now read two.txt").unwrap();
    assert_eq!(run, 2, "run IDs continue");
    let (events, reason) = second.finish(run);
    assert_eq!(reason, FinishReason::Done);
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::Agent {
            event: AgentEvent::TurnDone { turn: 3, .. },
            ..
        }
    )));
    // The first request after resume carries the restored conversation.
    let request = format!("{:?}", second.provider.requests()[0].messages);
    assert!(
        request.contains("first file text") && request.contains("read one.txt"),
        "{request}"
    );
    rt.block_on(second.session.shutdown());

    let saved = store.load_snapshot("chat-1").unwrap().unwrap();
    let coords: Vec<(u64, RunId, u32)> = saved.transcript.iter().map(|r| (r.seq, r.run, r.turn)).collect();
    assert_eq!(
        coords,
        [
            (0, 1, 1),
            (1, 1, 1),
            (2, 1, 1),
            (3, 1, 2),
            (4, 2, 3),
            (5, 2, 3),
            (6, 2, 3),
            (7, 2, 4)
        ]
    );
    assert_eq!((saved.last_run, saved.turns), (2, 4));
}

#[test]
fn a_run_cut_off_mid_flight_comes_back_failed_with_its_prompt_queued_and_held() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let store = Arc::new(MemorySnapshotStore::new());
    let options = SessionOptions {
        id: Some("chat-2".into()),
        store: Some(store.clone()),
        title_generator: None,
    };
    let mut first = open(&rt, dir.path(), vec![blocker("r1")], options);
    let run = first.session.prompt("run it").unwrap();
    first.approval();
    rt.block_on(first.session.flush_snapshots());
    // What a crash would leave behind: the snapshot written at run start (or at the approval).
    let mut crashed = store.load_snapshot("chat-2").unwrap().unwrap();
    assert!(!crashed.runs.last().unwrap().state.is_terminal());
    // A snapshot from before pending prompts were saved (restored prompts are tested in restore_prompts.rs).
    crashed.pending_prompts.clear();
    assert_eq!(crashed.last_run, run);
    rt.block_on(first.session.shutdown());

    let provider = scripted(vec![done("again")]);
    let (session, events) = rt
        .block_on(Session::resume(
            config(dir.path(), &provider),
            rt.handle().clone(),
            crashed,
            None,
        ))
        .unwrap();
    let mut second = Live {
        session,
        events,
        provider,
    };
    let seen = second.until(|e| matches!(e, SessionEvent::QueueChanged { .. }));
    assert!(matches!(
        seen.last(),
        Some(SessionEvent::QueueChanged { items, held: true }) if items.len() == 1 && items[0].text == "run it"
    ));
    let snapshot = second.session.snapshot();
    let last = snapshot.runs.last().unwrap();
    assert_eq!((last.run, last.state), (run, RunState::Failed));
    assert_eq!(last.detail.as_deref(), Some(INTERRUPTED_BY_RESTART));
    let next = second.session.release_queue().unwrap().unwrap();
    assert_eq!(next, run + 1);
    assert_eq!(second.finish(next).1, FinishReason::Done);
    assert!(last_user_text(&second.provider, 0).contains("run it"));
    rt.block_on(second.session.shutdown());
}

#[test]
fn resume_rejects_bad_snapshots_with_typed_errors() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let other = workspace();
    let h = open(&rt, dir.path(), vec![], SessionOptions::default());
    let good = h.session.snapshot();
    rt.block_on(h.session.shutdown());
    let provider = scripted(vec![]);
    let try_resume = |root: &Path, snapshot: SessionSnapshot| {
        rt.block_on(Session::resume(
            config(root, &provider),
            rt.handle().clone(),
            snapshot,
            None,
        ))
        .map(|_| ())
    };

    assert!(matches!(
        try_resume(other.path(), good.clone()),
        Err(ResumeError::WorkspaceMismatch { .. })
    ));
    let mut s = good.clone();
    s.version = 2;
    assert!(matches!(
        try_resume(dir.path(), s),
        Err(ResumeError::UnsupportedVersion { found: 2, .. })
    ));
    let mut s = good.clone();
    s.model = "gone".into();
    assert!(matches!(try_resume(dir.path(), s), Err(ResumeError::Model(_))));
    let mut s = good.clone();
    s.last_run = 1;
    s.transcript = vec![mc_runtime::TranscriptRecord {
        seq: 0,
        run: 1,
        turn: 9,
        entry: Entry::User("x".into()),
    }];
    assert!(matches!(
        try_resume(dir.path(), s),
        Err(ResumeError::InvalidSnapshot(_))
    ));
    assert_eq!(try_resume(dir.path(), good), Ok(()));

    let store = Arc::new(MemorySnapshotStore::new());
    let missing = rt.block_on(Session::resume_from_store(
        config(dir.path(), &provider),
        rt.handle().clone(),
        store.clone(),
        "nope",
    ));
    assert!(matches!(missing, Err(ResumeError::NotFound(id)) if id == "nope"));
    store.put_raw("bad", "{");
    let corrupt = rt.block_on(Session::resume_from_store(
        config(dir.path(), &provider),
        rt.handle().clone(),
        store,
        "bad",
    ));
    assert!(matches!(corrupt, Err(ResumeError::Store(SnapshotError::Corrupt(_)))));
}

#[test]
fn snapshot_store_failures_are_reported_and_the_session_keeps_working() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let store = Arc::new(MemorySnapshotStore::new());
    store.set_failing(Some(SnapshotError::Io("disk full".into())));
    let options = SessionOptions {
        id: None,
        store: Some(store.clone()),
        title_generator: None,
    };
    let mut h = open(&rt, dir.path(), vec![done("one"), done("two")], options);
    let seen = h.until(|e| matches!(e, SessionEvent::SnapshotFailed { .. }));
    assert!(matches!(
        seen.last(),
        Some(SessionEvent::SnapshotFailed { message, .. }) if message.contains("disk full")
    ));
    let run = h.session.prompt("hi").unwrap();
    assert_eq!(h.finish(run).1, FinishReason::Done);
    store.set_failing(None);
    let run = h.session.prompt("again").unwrap();
    assert_eq!(h.finish(run).1, FinishReason::Done);
    rt.block_on(h.session.flush_snapshots());
    let id = h.session.id().to_owned();
    let saved = store.load_snapshot(&id).unwrap().unwrap();
    assert_eq!(saved.last_run, 2);
    assert_eq!(
        saved.runs.iter().map(|r| r.state).collect::<Vec<_>>(),
        [RunState::Finished; 2]
    );
    rt.block_on(h.session.shutdown());
}

#[test]
fn open_with_rejects_an_empty_session_id() {
    let rt = Runtime::new().unwrap();
    let dir = workspace();
    let provider = scripted(vec![]);
    let result = rt.block_on(Session::open_with(
        config(dir.path(), &provider),
        rt.handle().clone(),
        SessionOptions {
            id: Some(" ".into()),
            store: None,
            title_generator: None,
        },
    ));
    assert!(result.is_err());
}
