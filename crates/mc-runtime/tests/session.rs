//! Offline coverage of the session facade: a scripted provider, a real workspace, no network.
//!
//! The tests drive the facade the way a UI would: plain threads, a runtime owned by the host and polling with
//! `try_recv`, never awaiting events on the test's own thread except through `block_on` for the async calls.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent, FinishReason, ResultOrigin, WRITE_DENIED,
    testing::{Script, ScriptedProvider},
};
use mc_llm::{Event, Message, StopReason};
use mc_runtime::{
    ApprovalDecision, ApprovalError, ApprovalOutcome, ApprovalReply, ApprovalRequest, HostConfig, Mode, Remember,
    RuntimeSettings, Session, SessionError, SessionEvent, SessionEvents,
};
use mc_settings::{CredentialStore, MemoryCredentialBackend, Paths, ProjectDefaults, SessionOverrides, Settings};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n[models.mock-b]\nprovider = \"prov-b\"\n";
const WAIT: Duration = Duration::from_secs(20);

struct Harness {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
    built_for: Arc<Mutex<Vec<String>>>,
    dir: tempfile::TempDir,
}

fn harness(scripts: Vec<Script>) -> Harness {
    harness_with(scripts, |_| {})
}

fn harness_with(scripts: Vec<Script>, tweak: impl FnOnce(&mut HostConfig)) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("one.txt"), "first file text\n").unwrap();
    std::fs::write(dir.path().join("two.txt"), "second file text\n").unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let built_for = Arc::new(Mutex::new(Vec::new()));
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    tweak(&mut config);
    let (scripted, log) = (provider.clone(), built_for.clone());
    config.providers = Arc::new(move |spec| {
        log.lock().unwrap().push(spec.provider.clone());
        Ok(scripted.clone())
    });
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    Harness {
        rt,
        session,
        events,
        provider,
        built_for,
        dir,
    }
}

fn read_then_done(path: &str, id: &str, answer: &str) -> [Script; 2] {
    [
        Script::new()
            .call(id, "read", &format!(r#"{{"path":"{path}"}}"#))
            .stop(StopReason::ToolUse),
        Script::new().text(answer).stop(StopReason::EndTurn),
    ]
}

impl Harness {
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

    fn finish(&mut self) -> (Vec<SessionEvent>, FinishReason) {
        let seen = self.until(|e| {
            matches!(
                e,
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

fn tool_results(events: &[SessionEvent]) -> Vec<(String, bool, ResultOrigin)> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Agent {
                event: AgentEvent::ToolResult {
                    text, is_error, origin, ..
                },
                ..
            } => Some((text.clone(), *is_error, *origin)),
            _ => None,
        })
        .collect()
}

#[test]
fn multi_turn_reads_share_one_conversation() {
    let [a1, a2] = read_then_done("one.txt", "c1", "read one");
    let [b1, b2] = read_then_done("two.txt", "c2", "read two");
    let mut h = harness(vec![a1, a2, b1, b2]);
    assert!(
        matches!(h.events.try_recv(), Err(TryRecvError::Empty)),
        "nothing before a prompt"
    );

    let first = h.session.prompt("read one.txt").unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(events.first(), Some(&SessionEvent::RunStarted { run: first }));
    let results = tool_results(&events);
    assert_eq!(results.len(), 1);
    assert!(results[0].0.contains("first file text") && !results[0].1);

    // Finished is delivered only once the session is idle again, so the next prompt is accepted straight away.
    assert_eq!(h.session.info().running, None);
    let second = h.session.prompt("now read two.txt").unwrap();
    assert_eq!(second, first + 1);
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(tool_results(&events)[0].0.contains("second file text"));

    // Four requests; the last one carries the whole conversation, including the first turn's tool result.
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 4);
    let last = format!("{:?}", requests[3].messages);
    assert!(
        last.contains("first file text") && last.contains("second file text"),
        "{last}"
    );
    assert!(last.contains("read one.txt") && last.contains("now read two.txt"));
    assert_eq!(h.provider.remaining(), 0);
    let info = h.session.info();
    assert_eq!(info.turns, 4);
    assert_eq!(info.model, "mock-a");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn one_prompt_in_flight_and_cancel_unwinds_cleanly() {
    let [c1, c2] = read_then_done("two.txt", "c1", "after cancel");
    let mut h = harness(vec![Script::new().text("working").hang(), c1, c2]);
    assert!(!h.session.cancel(), "cancel while idle is a no-op");

    h.session.prompt("start something slow").unwrap();
    assert_eq!(h.session.prompt("second"), Err(SessionError::Busy));
    assert_eq!(h.session.set_mode(Mode::Plan), Err(SessionError::Busy));
    assert_eq!(h.rt.block_on(h.session.set_model("mock-b")), Err(SessionError::Busy));

    h.until(|e| matches!(e, SessionEvent::Agent { event: AgentEvent::TextDelta(t), .. } if t == "working"));
    assert!(h.session.cancel());
    let (_, reason) = h.finish();
    assert_eq!(reason, FinishReason::Interrupted);
    assert_eq!(h.session.info().running, None);

    // The history stayed valid: a new prompt on the same session runs normally.
    h.session.prompt("read two.txt").unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(tool_results(&events)[0].0.contains("second file text"));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn cancel_right_after_prompt_is_not_lost() {
    for _ in 0..25 {
        let mut h = harness(vec![Script::new().text("never done").hang()]);
        h.session.prompt("go").unwrap();
        assert!(h.session.cancel());
        let (_, reason) = h.finish();
        assert_eq!(reason, FinishReason::Interrupted);
        h.rt.block_on(h.session.shutdown());
    }
}

#[test]
fn cancel_after_tool_results_keeps_them() {
    let mut h = harness(vec![
        Script::new()
            .call("c1", "read", r#"{"path":"one.txt"}"#)
            .stop(StopReason::ToolUse),
        Script::new().text("thinking about it").hang(),
    ]);
    h.session.prompt("read one.txt then ponder").unwrap();
    h.until(|e| {
        matches!(
            e,
            SessionEvent::Agent {
                event: AgentEvent::TextDelta(_),
                ..
            }
        )
    });
    h.session.cancel();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Interrupted);
    assert!(
        tool_results(&events).iter().all(|r| r.2 == ResultOrigin::Tool),
        "the finished read keeps its real result"
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn allow_write_off_refuses_edit_and_write_but_still_reads() {
    let mut h = harness_with(
        vec![
            Script::new()
                .call("w1", "write", r#"{"path":"new.txt","content":"hi\n"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("no write").stop(StopReason::EndTurn),
            Script::new()
                .call("e1", "edit", r#"{"input":"dummy"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("no edit").stop(StopReason::EndTurn),
            Script::new()
                .call("r1", "read", r#"{"path":"one.txt"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("read ok").stop(StopReason::EndTurn),
        ],
        |config| config.allow_write = false,
    );

    h.session.prompt("write a file").unwrap();
    let (events, _) = h.finish();
    let results = tool_results(&events);
    assert!(results[0].1 && results[0].0.contains(WRITE_DENIED), "{results:?}");
    assert_eq!(results[0].2, ResultOrigin::Rejected);
    assert!(!results[0].0.contains("unknown tool"), "edit and write stay registered");
    assert!(!h.dir.path().join("new.txt").exists());

    h.session.prompt("edit a file").unwrap();
    let (events, _) = h.finish();
    let results = tool_results(&events);
    assert!(results[0].1 && results[0].0.contains(WRITE_DENIED), "{results:?}");
    assert_eq!(results[0].2, ResultOrigin::Rejected);

    h.session.prompt("read one.txt").unwrap();
    let (events, _) = h.finish();
    let results = tool_results(&events);
    assert!(!results[0].1 && results[0].0.contains("first file text"), "{results:?}");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn plan_mode_blocks_writes_and_build_mode_allows_them() {
    let write = |id: &str| {
        Script::new()
            .call(id, "write", r#"{"path":"new.txt","content":"hi\n"}"#)
            .stop(StopReason::ToolUse)
    };
    let done = || Script::new().text("ok").stop(StopReason::EndTurn);
    let mut h = harness(vec![write("w1"), done(), write("w2"), done()]);

    h.session.set_mode(Mode::Plan).unwrap();
    assert_eq!(h.session.info().mode, Mode::Plan);
    assert_eq!(h.events.try_recv(), Ok(SessionEvent::ModeChanged(Mode::Plan)));
    h.session.prompt("write a file").unwrap();
    let (events, _) = h.finish();
    let results = tool_results(&events);
    assert!(
        results[0].1
            && results[0]
                .0
                .contains("Plan mode permits only read, search, plan and ask"),
        "{results:?}"
    );
    assert!(!h.dir.path().join("new.txt").exists());

    h.session.set_mode(Mode::Build).unwrap();
    h.session.prompt("write it now").unwrap();
    let (events, _) = h.finish();
    assert!(!tool_results(&events)[0].1, "{:?}", tool_results(&events));
    assert_eq!(std::fs::read_to_string(h.dir.path().join("new.txt")).unwrap(), "hi\n");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn run_tool_is_absent_without_approved_commands() {
    let mut h = harness(vec![
        Script::new()
            .call("r1", "run", r#"{"command":"echo hi"}"#)
            .stop(StopReason::ToolUse),
        Script::new().text("ok").stop(StopReason::EndTurn),
    ]);
    h.session.prompt("run it").unwrap();
    let (events, _) = h.finish();
    let results = tool_results(&events);
    assert!(
        results[0].1 && results[0].0.contains("unknown tool `run`"),
        "{results:?}"
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn model_switch_keeps_the_conversation_and_reports_errors() {
    let [a1, a2] = read_then_done("one.txt", "c1", "read one");
    let mut h = harness(vec![a1, a2, Script::new().text("still here").stop(StopReason::EndTurn)]);
    h.session.prompt("read one.txt").unwrap();
    h.finish();

    assert!(matches!(
        h.rt.block_on(h.session.set_model("nope")),
        Err(SessionError::Model(_))
    ));
    assert_eq!(h.session.info().model, "mock-a");
    h.rt.block_on(h.session.set_model("mock-a")).unwrap();
    h.rt.block_on(h.session.set_model("mock-b")).unwrap();
    assert_eq!(h.session.info().model, "mock-b");
    assert_eq!(h.built_for.lock().unwrap().as_slice(), ["prov-a", "prov-b"]);

    h.session.prompt("continue").unwrap();
    let (_, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    let last = h.provider.requests().pop().unwrap();
    assert_eq!(last.model, "mock-b");
    assert!(format!("{:?}", last.messages).contains("first file text"));
    assert!(h.session.models().contains(&"mock-b".to_owned()));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn reasoning_stays_private() {
    let mut h = harness(vec![
        Script::new()
            .event(Event::ThinkingDelta("SECRET chain of thought".into()))
            .event(Event::ReasoningSummaryDelta("checked the file".into()))
            .text("answer")
            .stop(StopReason::EndTurn),
    ]);
    h.session.prompt("think").unwrap();
    let (events, _) = h.finish();
    let agent_events: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Agent { event, .. } => Some(event),
            _ => None,
        })
        .collect();
    assert!(agent_events.contains(&&AgentEvent::Thinking));
    assert!(agent_events.contains(&&AgentEvent::ReasoningSummaryDelta("checked the file".into())));
    assert!(!format!("{events:?}").contains("SECRET"));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn shutdown_cancels_the_run_then_closes() {
    let mut h = harness(vec![Script::new().text("busy").hang()]);
    h.session.prompt("go").unwrap();
    h.until(|e| {
        matches!(
            e,
            SessionEvent::Agent {
                event: AgentEvent::TextDelta(_),
                ..
            }
        )
    });
    h.rt.block_on(h.session.shutdown());

    let tail = h.events.drain();
    let reasons: Vec<_> = tail
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Agent {
                event: AgentEvent::Finished(s),
                ..
            } => Some(s.reason.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(reasons, [FinishReason::Interrupted]);
    assert_eq!(tail.last(), Some(&SessionEvent::Closed));
    assert!(h.session.info().closed);
    assert_eq!(h.session.prompt("again"), Err(SessionError::Closed));
    assert_eq!(h.session.set_mode(Mode::Plan), Err(SessionError::Closed));
    h.rt.block_on(h.session.shutdown()); // idempotent
    assert!(h.events.drain().is_empty());
}

#[test]
fn dropping_the_session_cancels_and_closes_the_stream() {
    let h = harness(vec![Script::new().text("busy").hang()]);
    let Harness {
        rt,
        session,
        mut events,
        ..
    } = h;
    session.prompt("go").unwrap();
    drop(session);
    let deadline = Instant::now() + WAIT;
    let mut saw_closed = false;
    loop {
        match events.try_recv() {
            Ok(SessionEvent::Closed) => saw_closed = true,
            Ok(_) => {}
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "stream never ended");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    assert!(saw_closed);
    drop(rt);
}

#[test]
fn open_reports_configuration_errors() {
    let rt = Runtime::new().unwrap();
    let registry = ModelRegistry::from_toml_str(REGISTRY).unwrap();
    let config = HostConfig::new(std::env::temp_dir(), registry.clone(), "missing");
    assert!(rt.block_on(Session::open(config, rt.handle().clone())).is_err());
    let mut config = HostConfig::new(std::env::temp_dir(), registry, "mock-a");
    config.providers = Arc::new(|_| Err("no key".into()));
    assert_eq!(
        rt.block_on(Session::open(config, rt.handle().clone())).err().as_deref(),
        Some("no key")
    );
}

// ---- Asynchronous command approval (PLAN.md §22.1.2) ----

fn run_call(id: &str, cmd: &str) -> Script {
    Script::new()
        .call(id, "run", &format!(r#"{{"cmd":"{cmd}"}}"#))
        .stop(StopReason::ToolUse)
}

fn run_call_why(id: &str, cmd: &str, why: &str) -> Script {
    Script::new()
        .call(id, "run", &serde_json::json!({"cmd":cmd,"why":why}).to_string())
        .stop(StopReason::ToolUse)
}

fn approving(scripts: Vec<Script>) -> Harness {
    harness_with(scripts, |config| config.approve_commands = true)
}

fn marker_command(file: &str) -> String {
    if cfg!(windows) {
        format!("Set-Content -Path {file} -Value marker")
    } else {
        format!("touch {file}")
    }
}

fn request_of(events: &[SessionEvent]) -> ApprovalRequest {
    events
        .iter()
        .find_map(|e| match e {
            SessionEvent::ApprovalRequested(request) => Some(request.clone()),
            _ => None,
        })
        .expect("an approval request")
}

fn resolutions(events: &[SessionEvent]) -> Vec<ApprovalOutcome> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ApprovalResolved { outcome, .. } => Some(*outcome),
            _ => None,
        })
        .collect()
}

fn wait_for_request(h: &mut Harness) -> ApprovalRequest {
    request_of(&h.until(|e| matches!(e, SessionEvent::ApprovalRequested(_))))
}

fn no_requests(events: &[SessionEvent]) -> bool {
    events.iter().all(|e| !matches!(e, SessionEvent::ApprovalRequested(_)))
}

#[test]
fn approved_command_runs_once_with_full_request_identity() {
    let mut h = approving(vec![
        run_call_why("r1", &marker_command("approved.txt"), "  Checks the fix with tests.  "),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(request.run, run);
    assert_eq!(request.call_id, "r1");
    assert_eq!(request.command, marker_command("approved.txt"));
    assert_eq!(request.reason.as_deref(), Some("Checks the fix with tests."));
    assert!(
        !h.dir.path().join("approved.txt").exists(),
        "nothing runs before the answer"
    );
    assert_eq!(
        std::fs::canonicalize(&request.cwd).unwrap(),
        std::fs::canonicalize(h.dir.path()).unwrap()
    );
    assert_eq!(
        h.session.respond_approval(run, request.id, ApprovalDecision::Allow),
        Ok(())
    );

    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Allowed]);
    let results = tool_results(&events);
    assert!(!results[0].1, "{results:?}");
    assert!(h.dir.path().join("approved.txt").exists(), "the approved command ran");

    // The answer is final: repeating it, even with the opposite decision, is rejected.
    assert_eq!(
        h.session.respond_approval(run, request.id, ApprovalDecision::Deny),
        Err(ApprovalError::AlreadyAnswered)
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn blank_approval_reason_is_omitted() {
    let mut h = approving(vec![
        run_call_why("r1", "echo blank-reason", "  \t "),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(request.reason, None);
    assert_eq!(
        h.session.respond_approval(run, request.id, ApprovalDecision::Deny),
        Ok(())
    );
    h.finish();
}

#[test]
fn denied_command_never_runs_and_the_model_sees_a_denial() {
    let command = marker_command("denied.txt");
    let mut h = approving(vec![
        run_call("r1", &command),
        Script::new().text("ok").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(request.command, command);
    h.session
        .respond_approval(run, request.id, ApprovalDecision::Deny)
        .unwrap();

    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Denied]);
    let results = tool_results(&events);
    assert!(
        results[0].1 && results[0].0.contains("needs user approval"),
        "{results:?}"
    );
    assert!(!h.dir.path().join("denied.txt").exists());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn cancel_denies_the_pending_command_and_rejects_the_late_reply() {
    let mut h = approving(vec![run_call("r1", &marker_command("cancelled.txt"))]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert!(h.session.cancel());

    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Interrupted);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Cancelled]);
    let resolved_at = events
        .iter()
        .position(|e| matches!(e, SessionEvent::ApprovalResolved { .. }));
    assert!(resolved_at.is_some() && resolved_at < Some(events.len() - 1));
    assert_eq!(
        h.session.respond_approval(run, request.id, ApprovalDecision::Allow),
        Err(ApprovalError::Stale)
    );
    assert!(!h.dir.path().join("cancelled.txt").exists());
    assert_eq!(h.session.info().running, None);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn shutdown_denies_the_pending_command() {
    let mut h = approving(vec![run_call("r1", &marker_command("shut.txt"))]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    h.rt.block_on(h.session.shutdown());

    let tail = h.events.drain();
    assert_eq!(resolutions(&tail), [ApprovalOutcome::Cancelled]);
    assert_eq!(tail.last(), Some(&SessionEvent::Closed));
    assert_eq!(
        h.session.respond_approval(run, request.id, ApprovalDecision::Allow),
        Err(ApprovalError::Stale)
    );
    assert!(!h.dir.path().join("shut.txt").exists());
}

#[test]
fn dropping_the_session_denies_the_pending_command() {
    let mut h = approving(vec![run_call("r1", &marker_command("dropped.txt"))]);
    h.session.prompt("run it").unwrap();
    wait_for_request(&mut h);
    let Harness {
        rt,
        session,
        mut events,
        dir,
        ..
    } = h;
    drop(session);
    let deadline = Instant::now() + WAIT;
    let mut outcomes = Vec::new();
    loop {
        match events.try_recv() {
            Ok(SessionEvent::ApprovalResolved { outcome, .. }) => outcomes.push(outcome),
            Ok(_) => {}
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "stream never ended");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    assert_eq!(outcomes, [ApprovalOutcome::Cancelled]);
    assert!(!dir.path().join("dropped.txt").exists());
    drop(rt);
}

#[test]
fn replies_for_unknown_or_other_runs_are_rejected_and_leave_the_request_pending() {
    let mut h = approving(vec![
        run_call("r1", &marker_command("pending.txt")),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(
        h.session.respond_approval(run, request.id + 1, ApprovalDecision::Allow),
        Err(ApprovalError::Unknown)
    );
    assert_eq!(
        h.session.respond_approval(run, 0, ApprovalDecision::Allow),
        Err(ApprovalError::Unknown)
    );
    assert_eq!(
        h.session.respond_approval(run + 1, request.id, ApprovalDecision::Allow),
        Err(ApprovalError::Stale)
    );
    assert!(
        h.events
            .drain()
            .iter()
            .all(|e| !matches!(e, SessionEvent::ApprovalResolved { .. }))
    );
    // The genuine reply still works afterwards.
    h.session
        .respond_approval(run, request.id, ApprovalDecision::Allow)
        .unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(!tool_results(&events)[0].1);
    assert!(h.dir.path().join("pending.txt").exists());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn an_old_approval_never_authorises_a_later_run() {
    let mut h = approving(vec![
        run_call("r1", "echo once"),
        Script::new().text("done").stop(StopReason::EndTurn),
        run_call("r2", "echo twice"),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let first = h.session.prompt("run it").unwrap();
    let old = wait_for_request(&mut h);
    h.session
        .respond_approval(first, old.id, ApprovalDecision::Allow)
        .unwrap();
    h.finish();

    let second = h.session.prompt("again").unwrap();
    let fresh = wait_for_request(&mut h);
    assert_ne!(fresh.id, old.id);
    assert_eq!(fresh.run, second);
    assert_eq!(
        h.session.respond_approval(second, old.id, ApprovalDecision::Allow),
        Err(ApprovalError::AlreadyAnswered)
    );
    assert_eq!(
        h.session.respond_approval(first, fresh.id, ApprovalDecision::Allow),
        Err(ApprovalError::Stale)
    );
    h.session.cancel();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Interrupted);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Cancelled]);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn allowlisted_commands_run_without_a_prompt() {
    let mut h = harness_with(
        vec![
            run_call("r1", &marker_command("listed.txt")),
            Script::new().text("done").stop(StopReason::EndTurn),
        ],
        |config| {
            config.approve_commands = true;
            config.run_commands = vec![marker_command("listed.txt")];
        },
    );
    h.session.prompt("run it").unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(no_requests(&events));
    assert!(!tool_results(&events)[0].1);
    assert!(h.dir.path().join("listed.txt").exists());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_command_that_is_not_the_exact_allowlisted_string_still_asks() {
    let mut h = harness_with(
        vec![
            run_call("r1", "echo listed again"),
            Script::new().text("x").stop(StopReason::EndTurn),
        ],
        |config| {
            config.approve_commands = true;
            config.run_commands = vec!["echo listed".into()];
        },
    );
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(request.command, "echo listed again");
    h.session
        .respond_approval(run, request.id, ApprovalDecision::Deny)
        .unwrap();
    let (events, _) = h.finish();
    assert!(tool_results(&events)[0].1);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn plan_mode_refuses_run_before_any_approval_is_requested() {
    let mut h = approving(vec![
        run_call("r1", "echo nope"),
        Script::new().text("ok").stop(StopReason::EndTurn),
    ]);
    h.session.set_mode(Mode::Plan).unwrap();
    h.session.prompt("run it").unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(no_requests(&events));
    let results = tool_results(&events);
    assert!(
        results[0].1
            && results[0]
                .0
                .contains("Plan mode permits only read, search, plan and ask"),
        "{results:?}"
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn without_opt_in_unlisted_commands_keep_the_cli_behaviour() {
    let mut h = harness_with(
        vec![
            run_call("r1", "echo hi"),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        |config| config.run_commands = vec!["echo other".into()],
    );
    h.session.prompt("run it").unwrap();
    let (events, _) = h.finish();
    assert!(no_requests(&events));
    assert!(tool_results(&events)[0].0.contains("needs user approval"));
    h.rt.block_on(h.session.shutdown());
}

fn executed_commands(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEvent::Agent {
                event: AgentEvent::ToolResult { command, .. },
                ..
            } => command.as_ref().and_then(|command| command.executed.clone()),
            _ => None,
        })
        .collect()
}

fn system_notes(provider: &ScriptedProvider) -> Vec<String> {
    provider
        .requests()
        .iter()
        .flat_map(|request| request.messages.iter())
        .filter_map(|message| match message {
            Message::System { content } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

fn poll_until(events: &mut SessionEvents, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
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

fn poll_finish(events: &mut SessionEvents) -> (Vec<SessionEvent>, FinishReason) {
    let seen = poll_until(events, |event| {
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

struct Opened {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
}

fn shell_runtime(home: &std::path::Path) -> RuntimeSettings {
    let runtime = RuntimeSettings::new(
        Paths::app_dirs(home.join("data"), home.join("config")),
        CredentialStore::new(Arc::new(MemoryCredentialBackend::default())),
    );
    let mut settings = Settings::default();
    settings.general.default_model = Some("mock-a".into());
    settings.permissions.allow_shell = true;
    runtime.save(&settings, 0).unwrap();
    runtime
}

fn open_saved(runtime: &RuntimeSettings, workspace: &std::path::Path, scripts: Vec<Script>) -> Opened {
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut config = runtime
        .host_config(
            workspace,
            ModelRegistry::from_toml_str(REGISTRY).unwrap(),
            &SessionOverrides::default(),
        )
        .unwrap();
    config.bare = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    Opened { rt, session, events }
}

#[test]
fn an_edited_command_runs_the_edited_text_and_the_model_sees_one_note() {
    let original = marker_command("original.txt");
    let edited = marker_command("edited.txt");
    let mut h = approving(vec![
        run_call("r1", &original),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    h.session
        .respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: Some(edited.clone()),
                remember: Remember::Session,
            },
        )
        .unwrap();

    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(h.dir.path().join("edited.txt").exists(), "the edited command ran");
    assert!(
        !h.dir.path().join("original.txt").exists(),
        "the original command did not run"
    );
    assert_eq!(executed_commands(&events), vec![edited.clone()]);
    let notes = system_notes(&h.provider);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(&edited), "{notes:?}");
    assert!(!notes[0].contains("original.txt"), "{notes:?}");
    assert!(!notes[0].contains('\n') && !notes[0].contains("diff"), "{notes:?}");
    assert_eq!(h.session.session_allowlist(), vec![edited]);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn session_scope_auto_allows_the_next_identical_call_until_it_is_removed() {
    let command = marker_command("session.txt");
    let mut h = approving(vec![
        run_call("r1", &command),
        run_call("r2", &command),
        Script::new().text("done").stop(StopReason::EndTurn),
        run_call("r3", &command),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    h.session
        .respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: None,
                remember: Remember::Session,
            },
        )
        .unwrap();

    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(
        no_requests(&events),
        "the second identical call must not ask: {events:#?}"
    );
    assert_eq!(executed_commands(&events), vec![command.clone(), command.clone()]);
    assert_eq!(h.session.session_allowlist(), vec![command.clone()]);
    assert!(h.session.remove_session_allowance(&command));
    assert!(h.session.session_allowlist().is_empty());
    assert!(!h.session.remove_session_allowance(&command));

    let run = h.session.prompt("again").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(request.command, command);
    h.session
        .respond_approval(run, request.id, ApprovalDecision::Deny)
        .unwrap();
    let (events, _) = h.finish();
    assert_eq!(resolutions(&events), [ApprovalOutcome::Denied]);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_blank_edit_is_rejected_and_a_later_denial_still_runs_nothing() {
    let mut h = approving(vec![
        run_call("r1", &marker_command("blank.txt")),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(
        h.session.respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: Some("   ".into()),
                remember: Remember::Session,
            },
        ),
        Err(ApprovalError::EmptyCommand)
    );
    assert!(
        h.events
            .drain()
            .iter()
            .all(|event| !matches!(event, SessionEvent::ApprovalResolved { .. }))
    );
    assert!(h.session.session_allowlist().is_empty());
    assert!(!h.dir.path().join("blank.txt").exists());

    h.session
        .respond_approval(run, request.id, ApprovalDecision::Deny)
        .unwrap();
    let (events, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Denied]);
    assert!(!h.dir.path().join("blank.txt").exists());
    assert!(h.session.session_allowlist().is_empty());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn project_remember_without_a_settings_store_stays_pending() {
    let mut h = approving(vec![
        run_call("r1", &marker_command("nostore.txt")),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    let run = h.session.prompt("run it").unwrap();
    let request = wait_for_request(&mut h);
    assert_eq!(
        h.session.respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: None,
                remember: Remember::Project,
            },
        ),
        Err(ApprovalError::NotPersisted)
    );
    assert_eq!(
        h.session.forget_project_command("echo nowhere"),
        Err(ApprovalError::NotPersisted)
    );
    assert!(h.session.session_allowlist().is_empty());
    h.session
        .respond_approval(run, request.id, ApprovalDecision::Allow)
        .unwrap();
    let (_, reason) = h.finish();
    assert_eq!(reason, FinishReason::Done);
    assert!(h.dir.path().join("nostore.txt").exists());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn project_scope_persists_and_a_new_session_auto_allows_the_same_command() {
    let home = tempfile::tempdir().unwrap();
    let workspace = home.path().join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let runtime = shell_runtime(home.path());
    let command = marker_command("project.txt");

    let mut first = open_saved(
        &runtime,
        &workspace,
        vec![
            run_call("r1", &command),
            Script::new().text("done").stop(StopReason::EndTurn),
        ],
    );
    let run = first.session.prompt("run it").unwrap();
    let request = request_of(&poll_until(&mut first.events, |event| {
        matches!(event, SessionEvent::ApprovalRequested(_))
    }));
    first
        .session
        .respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: None,
                remember: Remember::Project,
            },
        )
        .unwrap();
    let (_, reason) = poll_finish(&mut first.events);
    assert_eq!(reason, FinishReason::Done);
    assert!(workspace.join("project.txt").exists());
    assert_eq!(runtime.load().unwrap().commands_for(&workspace), vec![command.clone()]);
    let user_file = std::fs::read_to_string(runtime.paths().config_file()).unwrap();
    assert!(user_file.contains(&command), "{user_file}");
    assert!(!ProjectDefaults::path_for(&workspace).exists());
    first.rt.block_on(first.session.shutdown());

    let mut second = open_saved(
        &runtime,
        &workspace,
        vec![
            run_call("r2", &command),
            Script::new().text("done").stop(StopReason::EndTurn),
            run_call("r3", &command),
            Script::new().text("done").stop(StopReason::EndTurn),
        ],
    );
    second.session.prompt("again").unwrap();
    let (events, reason) = poll_finish(&mut second.events);
    assert_eq!(reason, FinishReason::Done);
    assert!(
        no_requests(&events),
        "a remembered project command must not ask: {events:#?}"
    );
    assert!(second.session.session_allowlist().is_empty());
    assert!(
        second.session.forget_project_command(&command).unwrap(),
        "the persisted grant is removed"
    );
    assert!(runtime.load().unwrap().commands_for(&workspace).is_empty());

    let run = second.session.prompt("once more").unwrap();
    let request = request_of(&poll_until(&mut second.events, |event| {
        matches!(event, SessionEvent::ApprovalRequested(_))
    }));
    assert_eq!(request.command, command);
    second
        .session
        .respond_approval(run, request.id, ApprovalDecision::Deny)
        .unwrap();
    let (events, _) = poll_finish(&mut second.events);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Denied]);
    second.rt.block_on(second.session.shutdown());
}

#[test]
fn a_stale_project_revision_leaves_the_approval_pending_until_retried() {
    let home = tempfile::tempdir().unwrap();
    let workspace = home.path().join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let runtime = shell_runtime(home.path());
    let command = marker_command("stale.txt");
    let mut opened = open_saved(
        &runtime,
        &workspace,
        vec![
            run_call("r1", &command),
            Script::new().text("done").stop(StopReason::EndTurn),
        ],
    );
    let run = opened.session.prompt("run it").unwrap();
    let request = request_of(&poll_until(&mut opened.events, |event| {
        matches!(event, SessionEvent::ApprovalRequested(_))
    }));

    let mut current = runtime.load().unwrap();
    assert_eq!(current.revision, 1);
    current.general.locale = Some("en".into());
    runtime.save(&current, current.revision).unwrap();

    assert_eq!(
        opened.session.respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: None,
                remember: Remember::Project,
            },
        ),
        Err(ApprovalError::RevisionConflict { expected: 1, actual: 2 })
    );
    assert!(!workspace.join("stale.txt").exists());
    assert!(runtime.load().unwrap().commands_for(&workspace).is_empty());
    assert!(
        opened
            .events
            .drain()
            .iter()
            .all(|event| !matches!(event, SessionEvent::ApprovalResolved { .. }))
    );

    opened
        .session
        .respond_approval(
            run,
            request.id,
            ApprovalReply::Allow {
                command: None,
                remember: Remember::Project,
            },
        )
        .unwrap();
    let (events, reason) = poll_finish(&mut opened.events);
    assert_eq!(reason, FinishReason::Done);
    assert_eq!(resolutions(&events), [ApprovalOutcome::Allowed]);
    assert!(workspace.join("stale.txt").exists());
    assert_eq!(runtime.load().unwrap().commands_for(&workspace), vec![command]);
    assert!(!ProjectDefaults::path_for(&workspace).exists());
    opened.rt.block_on(opened.session.shutdown());
}
