//! Subagent tasks: start, live `SessionEvent::Task` rows, list/history, cancel, limits and the `task` tool,
//! all against a scripted provider and a temporary workspace.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{
    ChatView, HostConfig, Session, SessionEvent, SessionEvents, TaskError, TaskEvent, TaskPhase, TaskRole, TaskStart,
    apply,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock]\nprovider = \"mock\"\n";
const WAIT: Duration = Duration::from_secs(20);

struct Harness {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    seen: Vec<SessionEvent>,
    _dir: tempfile::TempDir,
}

fn harness(scripts: Vec<Script>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    Harness {
        rt,
        session,
        events,
        seen: Vec::new(),
        _dir: dir,
    }
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
}

fn is_transition(event: &SessionEvent, task: &str, phase: TaskPhase) -> bool {
    matches!(event, SessionEvent::Task { task_id, event: TaskEvent::Record(r) }
        if task_id == task && r.phase == phase && r.kind == mc_task_history::RecordKind::Transition)
}

fn finished(event: &SessionEvent) -> bool {
    matches!(
        event,
        SessionEvent::Agent {
            event: AgentEvent::Finished(_),
            ..
        }
    )
}

impl Harness {
    /// Reads events until `pred` matches one; everything read is kept in `seen`.
    fn until(&mut self, mut pred: impl FnMut(&SessionEvent) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    let hit = pred(&event);
                    self.seen.push(event);
                    if hit {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out; saw {:#?}", self.seen);
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryRecvError::Disconnected) => panic!("event stream closed; saw {:#?}", self.seen),
            }
        }
    }

    fn until_phase(&mut self, task: &str, phase: TaskPhase) {
        let task = task.to_owned();
        self.until(move |event| is_transition(event, &task, phase));
    }

    /// Transition phases of `task` seen so far, in order.
    fn phases(&self, task: &str) -> Vec<TaskPhase> {
        self.seen
            .iter()
            .filter_map(|event| match event {
                SessionEvent::Task {
                    task_id,
                    event: TaskEvent::Record(r),
                } if task_id == task && r.kind == mc_task_history::RecordKind::Transition => Some(r.phase),
                _ => None,
            })
            .collect()
    }

    fn task_results(&self) -> Vec<(String, bool)> {
        self.seen
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Agent {
                    event:
                        AgentEvent::ToolResult {
                            name, text, is_error, ..
                        },
                    ..
                } if name == "task" => Some((text.clone(), *is_error)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn explore_task_streams_rows_and_reports() {
    let mut h = harness(vec![
        Script::new()
            .text("the answer is 42")
            .usage(10, 5)
            .stop(StopReason::EndTurn),
    ]);
    let id = h
        .session
        .start_task(TaskStart::new(TaskRole::Explore, "find the answer"))
        .unwrap();
    assert_eq!(id, "task-1");
    h.until_phase(&id, TaskPhase::Succeeded);
    assert_eq!(
        h.phases(&id),
        [
            TaskPhase::Queued,
            TaskPhase::Starting,
            TaskPhase::Running,
            TaskPhase::Succeeded
        ]
    );
    let report_at = h
        .seen
        .iter()
        .position(
            |e| matches!(e, SessionEvent::Task { event: TaskEvent::Report { text }, .. } if text == "the answer is 42"),
        )
        .expect("report event");
    let terminal_at = h
        .seen
        .iter()
        .position(|e| is_transition(e, &id, TaskPhase::Succeeded))
        .unwrap();
    assert!(report_at < terminal_at, "the report precedes the terminal row");

    let tasks = h.session.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].latest.phase, TaskPhase::Succeeded);
    assert_eq!(tasks[0].latest.budget.spent_tokens, 15);
    assert_eq!(tasks[0].latest.title, "find the answer");
    assert_eq!(tasks[0].report.as_deref(), Some("the answer is 42"));

    let history = h.session.task_history(&id).unwrap();
    assert!(history.windows(2).all(|w| w[0].seq < w[1].seq));
    assert_eq!(history.first().unwrap().phase, TaskPhase::Queued);
    assert_eq!(history.last().unwrap().phase, TaskPhase::Succeeded);
    assert!(history.iter().any(|r| r.kind == mc_task_history::RecordKind::Usage));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn reducer_builds_task_rows_and_ignores_replays() {
    let mut h = harness(vec![done("report text")]);
    let id = h
        .session
        .start_task(TaskStart::new(TaskRole::Review, "review it"))
        .unwrap();
    h.until_phase(&id, TaskPhase::Succeeded);
    let mut view = ChatView::new("mock");
    for event in &h.seen {
        apply(&mut view, event);
    }
    assert_eq!(view.tasks.len(), 1);
    let row = &view.tasks[0];
    assert_eq!(
        (row.task_id.as_str(), row.role, row.phase),
        ("task-1", TaskRole::Review, TaskPhase::Succeeded)
    );
    assert_eq!(row.report.as_deref(), Some("report text"));
    assert!(row.is_terminal());
    // Replaying the whole stream changes nothing.
    let before = view.tasks.clone();
    for event in &h.seen {
        apply(&mut view, event);
    }
    assert_eq!(view.tasks, before);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn cancel_a_running_task_is_idempotent() {
    let mut h = harness(vec![Script::new().text("working").hang()]);
    let id = h
        .session
        .start_task(TaskStart::new(TaskRole::Explore, "slow job"))
        .unwrap();
    h.until_phase(&id, TaskPhase::Running);
    assert_eq!(h.session.cancel_task(&id), Ok(true));
    h.until_phase(&id, TaskPhase::Cancelled);
    assert_eq!(
        h.phases(&id),
        [
            TaskPhase::Queued,
            TaskPhase::Starting,
            TaskPhase::Running,
            TaskPhase::Cancelling,
            TaskPhase::Cancelled
        ]
    );
    assert_eq!(h.session.cancel_task(&id), Ok(false));
    assert_eq!(h.session.tasks()[0].report, None);
    assert_eq!(
        h.session.cancel_task("task-99"),
        Err(TaskError::UnknownTask("task-99".into()))
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn refused_starts_change_nothing() {
    let h = harness(vec![]);
    assert_eq!(
        h.session.start_task(TaskStart::new(TaskRole::Explore, "   ")),
        Err(TaskError::EmptyBrief)
    );
    assert_eq!(
        h.session.start_task(TaskStart::new(TaskRole::Implement, "edit things")),
        Err(TaskError::RoleUnavailable(TaskRole::Implement))
    );
    let long = "x".repeat(mc_runtime::MAX_BRIEF_CHARS + 1);
    assert!(matches!(
        h.session.start_task(TaskStart::new(TaskRole::Explore, long)),
        Err(TaskError::BriefTooLong { .. })
    ));
    assert!(h.session.tasks().is_empty());
    assert_eq!(
        h.session.task_history("task-1"),
        Err(TaskError::UnknownTask("task-1".into()))
    );
    h.rt.block_on(h.session.shutdown());
    assert_eq!(
        h.session.start_task(TaskStart::new(TaskRole::Explore, "late")),
        Err(TaskError::Unavailable)
    );
}

#[test]
fn provider_failure_fails_the_task_with_a_reason() {
    let mut h = harness(vec![Script::new().fail("boom")]);
    let id = h
        .session
        .start_task(TaskStart::new(TaskRole::Explore, "doomed"))
        .unwrap();
    h.until_phase(&id, TaskPhase::Failed);
    let latest = h.session.tasks().remove(0).latest;
    assert_eq!(latest.phase, TaskPhase::Failed);
    assert!(latest.reason.unwrap().contains("boom"));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn spending_the_reserved_tokens_stops_the_task() {
    let mut h = harness(vec![
        Script::new().text("big").usage(250_000, 10).stop(StopReason::EndTurn),
    ]);
    let id = h
        .session
        .start_task(TaskStart::new(TaskRole::Explore, "expensive"))
        .unwrap();
    h.until_phase(&id, TaskPhase::Failed);
    let latest = h.session.tasks().remove(0).latest;
    assert_eq!(latest.reason.as_deref(), Some("token budget exhausted"));
    assert_eq!(latest.budget.spent_tokens, latest.budget.reserved_tokens);
    assert!(h.phases(&id).contains(&TaskPhase::Cancelling));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn at_most_four_tasks_run_at_once() {
    let h = harness((0..5).map(|_| Script::new().text("x").hang()).collect());
    let ids: Vec<String> = (0..4)
        .map(|i| {
            h.session
                .start_task(TaskStart::new(TaskRole::Explore, format!("job {i}")))
                .unwrap()
        })
        .collect();
    assert_eq!(
        h.session.start_task(TaskStart::new(TaskRole::Explore, "one too many")),
        Err(TaskError::TooManyRunning { max: 4 })
    );
    assert_eq!(h.session.tasks().len(), 4);
    // Shutdown cancels the running tasks.
    h.rt.block_on(h.session.shutdown());
    let board = h.session.task_board();
    for id in &ids {
        let summary = h.rt.block_on(board.wait(id, WAIT)).unwrap();
        assert_eq!(summary.latest.phase, TaskPhase::Cancelled, "{id}");
    }
}

#[test]
fn the_model_starts_and_waits_for_a_task() {
    // The parent issues `start` and `wait` in one turn; tools run in order, so the child takes script 2
    // before the parent's next request takes script 3.
    let parent_turn = Script::new()
        .call(
            "c1",
            "task",
            r#"{"a":"start","brief":"count the files","role":"explore"}"#,
        )
        .call("c2", "task", r#"{"a":"wait","id":"task-1","secs":30}"#)
        .stop(StopReason::ToolUse);
    let mut h = harness(vec![parent_turn, done("3 files"), done("parent done")]);
    h.session.prompt("delegate it").unwrap();
    h.until(finished);
    let results = h.task_results();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|(_, is_error)| !is_error), "{results:?}");
    assert_eq!(results[0].0, "started task-1");
    assert!(results[1].0.starts_with("task-1: succeeded"), "{}", results[1].0);
    assert!(results[1].0.ends_with("3 files"), "{}", results[1].0);
    assert_eq!(h.phases("task-1").last(), Some(&TaskPhase::Succeeded));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn the_task_tool_reports_bad_input_as_errors() {
    let parent_turn = Script::new()
        .call("c1", "task", r#"{"a":"start"}"#)
        .call("c2", "task", r#"{"a":"start","brief":"x","role":"implement"}"#)
        .call("c3", "task", r#"{"a":"cancel","id":"task-9"}"#)
        .call("c4", "task", r#"{"a":"dance"}"#)
        .stop(StopReason::ToolUse);
    let mut h = harness(vec![parent_turn, done("ok")]);
    h.session.prompt("misuse").unwrap();
    h.until(finished);
    let results = h.task_results();
    assert_eq!(results.len(), 4);
    assert!(results.iter().all(|(_, is_error)| *is_error), "{results:?}");
    assert!(h.session.tasks().is_empty());
    h.rt.block_on(h.session.shutdown());
}
