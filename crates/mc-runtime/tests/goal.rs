//! Goal mode (PLAN.md §21.6): a scripted provider, and a native probe binary as the verify command so the same
//! command works under PowerShell and `sh`. No network.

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
    ApprovalDecision, ApprovalOutcome, ChatView, GoalBudgetKind, GoalBudgets, GoalError, GoalFailure, GoalSpec,
    GoalState, GoalStatus, GoalStopReason as GoalStop, HostConfig, Mode, NoProgressKind, QueueId, RunState, Session,
    SessionEvent, SessionEvents, SessionSnapshot, SessionSnapshotStore, SqliteChatStore, apply,
};
use mc_tokens::ModelRegistry;
use serde_json::json;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n";
const PRICED: &str = "[models.mock-a]\nprovider = \"prov-a\"\n\
    price = { input = 1000000.0, output = 1000000.0, cache_write = 0.0, cache_read = 0.0 }\n";
const WAIT: Duration = Duration::from_secs(30);

/// A command both PowerShell and `sh` run: the native probe with `args`.
fn probe(args: &str) -> String {
    let exe = env!("CARGO_BIN_EXE_mc-goal-probe");
    if cfg!(windows) {
        format!("& \"{exe}\" {args}")
    } else {
        format!("\"{exe}\" {args}")
    }
}

struct Harness {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
    dir: tempfile::TempDir,
}

fn config(root: &Path, provider: &Arc<ScriptedProvider>, registry: &str) -> HostConfig {
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(registry).unwrap(), "mock-a");
    config.bare = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    config
}

fn open(scripts: Vec<Script>, registry: &str, allow: &[String], tweak: impl FnOnce(&mut HostConfig)) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut cfg = config(dir.path(), &provider, registry);
    cfg.run_commands = allow.to_vec();
    tweak(&mut cfg);
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(cfg, rt.handle().clone())).unwrap();
    Harness {
        rt,
        session,
        events,
        provider,
        dir,
    }
}

/// A harness whose verify command is on the exact allowlist, so nothing asks the user.
fn allowed(scripts: Vec<Script>, verify: &str) -> Harness {
    open(scripts, REGISTRY, &[verify.to_owned()], |_| {})
}

impl Harness {
    fn until(&mut self, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(SessionEvent::ChatTitled { .. }) => {}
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

    /// Everything up to the goal's terminal `GoalChanged` and the `Finished` of the run that ended it.
    fn goal_end(&mut self) -> Vec<SessionEvent> {
        let mut all = self.until(|e| matches!(e, SessionEvent::GoalChanged { goal } if !goal.state.is_running()));
        all.extend(self.until(is_finished));
        all
    }

    fn text(&mut self, text: &str) {
        self.until(|e| matches!(e, SessionEvent::Agent { event: AgentEvent::TextDelta(t), .. } if t == text));
    }

    fn requests(&self) -> String {
        self.provider
            .requests()
            .iter()
            .map(|request| format!("{:?}", request.messages))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn goal_of(&self) -> GoalStatus {
        self.session.goal().expect("a goal")
    }
}

fn is_finished(event: &SessionEvent) -> bool {
    matches!(
        event,
        SessionEvent::Agent {
            event: AgentEvent::Finished(_),
            ..
        }
    )
}

fn finish_reasons(events: &[SessionEvent]) -> Vec<FinishReason> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Agent {
                event: AgentEvent::Finished(summary),
                ..
            } => Some(summary.reason.clone()),
            _ => None,
        })
        .collect()
}

fn statuses(events: &[SessionEvent]) -> Vec<GoalStatus> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::GoalChanged { goal } => Some(goal.clone()),
            _ => None,
        })
        .collect()
}

/// One agent iteration: write `path`, then say so.
fn turn(path: &str, content: &str) -> Vec<Script> {
    vec![
        Script::new()
            .call("w", "write", &json!({"path": path, "content": content}).to_string())
            .usage(100, 50)
            .stop(StopReason::ToolUse),
        Script::new().text("done").usage(100, 50).stop(StopReason::EndTurn),
    ]
}

/// `n` iterations that each write a new file and never satisfy `goal.ok`.
fn busy_turns(n: usize) -> Vec<Script> {
    (0..n).flat_map(|i| turn(&format!("step{i}.txt"), "x\n")).collect()
}

fn spec(verify: &str, budgets: GoalBudgets) -> GoalSpec {
    GoalSpec::new("make goal.ok say pass", verify, budgets)
}

#[test]
fn passes_after_two_iterations_and_feeds_back_only_a_short_tail() {
    let verify = probe("check goal.ok");
    let mut scripts = turn("a.txt", "not yet\n");
    scripts.extend(turn("goal.ok", "pass\n"));
    let mut h = allowed(scripts, &verify);
    let first = h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    assert_eq!(first, 1);

    let events = h.goal_end();
    let goal = h.goal_of();
    assert_eq!(goal.state, GoalState::Passed);
    assert_eq!(goal.iteration, 2);
    let last = goal.last_verify.as_ref().unwrap();
    assert_eq!(last.exit_code, 0);
    assert_eq!(finish_reasons(&events), vec![FinishReason::Done, FinishReason::Done]);

    // The failed iteration reported exit 1 and a one-line tail; the model got exactly that, once.
    let seen = statuses(&events);
    let failed = seen
        .iter()
        .find_map(|g| g.last_verify.clone().filter(|v| v.exit_code != 0))
        .unwrap();
    assert_eq!(failed.exit_code, 1);
    assert_eq!(failed.tail, "missing goal.ok");
    assert_eq!(seen.first().unwrap().iteration, 1);
    assert!(seen.first().unwrap().state.is_running());
    assert!(
        seen.windows(2).all(|w| w[0].iteration <= w[1].iteration),
        "iterations never go back"
    );

    let requests = h.requests();
    assert!(requests.contains("[verify failed: exit 1]"), "{requests}");
    assert!(requests.contains("missing goal.ok"), "{requests}");

    // Two ordinary runs, back to back, then idle; used totals are counted for the goal.
    assert_eq!(h.session.snapshot().runs.len(), 2);
    assert_eq!(h.session.info().running, None);
    assert_eq!(goal.used.turns, 4);
    assert_eq!(goal.used.tokens, 4 * 150);
    assert_eq!(h.session.snapshot().goal, Some(goal));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn each_hard_budget_stops_the_loop() {
    let cases = [
        (GoalBudgets::iterations(1), GoalBudgetKind::Iterations, REGISTRY),
        (
            GoalBudgets {
                max_turns: Some(2),
                ..GoalBudgets::default()
            },
            GoalBudgetKind::Turns,
            REGISTRY,
        ),
        (
            GoalBudgets {
                max_tokens: Some(100),
                ..GoalBudgets::default()
            },
            GoalBudgetKind::Tokens,
            REGISTRY,
        ),
        (
            GoalBudgets {
                max_usd: Some(5.0),
                ..GoalBudgets::default()
            },
            GoalBudgetKind::Usd,
            PRICED,
        ),
        (
            GoalBudgets {
                max_wall_ms: Some(1),
                ..GoalBudgets::default()
            },
            GoalBudgetKind::WallTime,
            REGISTRY,
        ),
    ];
    for (budgets, which, registry) in cases {
        let verify = probe("check goal.ok");
        let mut h = open(busy_turns(3), registry, std::slice::from_ref(&verify), |_| {});
        h.session.start_goal(spec(&verify, budgets.clone())).unwrap();
        let events = h.goal_end();
        let goal = h.goal_of();
        assert_eq!(goal.state, GoalState::BudgetExhausted { which }, "{which:?}");
        assert_eq!(goal.iteration, 1, "{which:?}");
        assert_eq!(goal.last_verify.as_ref().unwrap().exit_code, 1);
        assert_eq!(goal.limits, budgets);
        assert_eq!(finish_reasons(&events), vec![FinishReason::Done]);
        assert_eq!(
            h.session.snapshot().runs.len(),
            1,
            "no iteration starts after the budget: {which:?}"
        );
        assert_eq!(h.session.info().running, None);
        h.rt.block_on(h.session.shutdown());
    }
}

#[test]
fn repeated_verify_output_is_no_progress() {
    let verify = probe("check goal.ok");
    let mut h = allowed(busy_turns(5), &verify);
    h.session
        .start_goal(spec(&verify, GoalBudgets::iterations(10)))
        .unwrap();
    h.goal_end();
    let goal = h.goal_of();
    assert_eq!(
        goal.state,
        GoalState::NoProgress {
            kind: NoProgressKind::RepeatedVerifyOutput
        }
    );
    // Three identical failures, with the model editing files every time.
    assert_eq!(goal.iteration, 3);
    assert_eq!(h.session.snapshot().runs.len(), 3);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn iterations_without_file_changes_are_no_progress() {
    let verify = probe("tick tick.txt");
    let scripts = (0..5)
        .map(|_| Script::new().text("thinking").usage(10, 10).stop(StopReason::EndTurn))
        .collect();
    let mut h = allowed(scripts, &verify);
    h.session
        .start_goal(spec(&verify, GoalBudgets::iterations(10)))
        .unwrap();
    h.goal_end();
    let goal = h.goal_of();
    // The verify output differs every time ("tick 1", "tick 2", ...), so only the no-change guard can fire.
    assert_eq!(
        goal.state,
        GoalState::NoProgress {
            kind: NoProgressKind::NoFileChanges
        }
    );
    assert_eq!(goal.iteration, 3);
    assert_eq!(goal.last_verify.as_ref().unwrap().tail, "tick 3");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn stop_goal_mid_run_interrupts_and_holds_the_queue() {
    let verify = probe("check goal.ok");
    let mut h = allowed(vec![Script::new().text("working").hang()], &verify);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.text("working");
    let queued = h.session.queue("later please").unwrap();
    let stopped = h.session.stop_goal().unwrap();
    assert_eq!(stopped.state, GoalState::Stopped { reason: GoalStop::User });
    let events = h.until(is_finished);
    assert_eq!(finish_reasons(&events), vec![FinishReason::Interrupted]);
    assert_eq!(h.goal_of().state, stopped.state);
    // Nothing verifies or continues, and the queued prompt waits (a stop is a cancel).
    let info = h.session.info();
    assert_eq!(info.running, None);
    assert!(info.queue_held);
    assert_eq!(
        h.session.queued().iter().map(|q| q.id).collect::<Vec<QueueId>>(),
        vec![queued]
    );
    assert_eq!(h.session.stop_goal(), Err(GoalError::NotRunning));
    assert_eq!(h.session.snapshot().runs.len(), 1);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn stop_goal_kills_a_running_verify_command() {
    let verify = probe("sleep 60000");
    let mut h = allowed(
        vec![Script::new().text("done").usage(1, 1).stop(StopReason::EndTurn)],
        &verify,
    );
    let started = Instant::now();
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.text("done");
    std::thread::sleep(Duration::from_millis(300));
    h.session.stop_goal().unwrap();
    h.until(is_finished);
    assert!(
        started.elapsed() < Duration::from_secs(25),
        "the verify command was killed"
    );
    assert_eq!(h.goal_of().state, GoalState::Stopped { reason: GoalStop::User });
    assert_eq!(h.session.info().running, None);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_cancel_ends_the_goal_and_continue_run_is_a_plain_run() {
    let verify = probe("check goal.ok");
    let mut h = allowed(
        vec![
            Script::new().text("working").hang(),
            Script::new().text("continued").stop(StopReason::EndTurn),
        ],
        &verify,
    );
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.text("working");
    assert_eq!(h.session.continue_run(), Err(mc_runtime::SessionError::Busy));
    assert_eq!(h.session.prompt("hi"), Err(mc_runtime::SessionError::Busy));
    assert!(h.session.cancel());
    h.goal_end();
    assert_eq!(
        h.goal_of().state,
        GoalState::Stopped {
            reason: GoalStop::Cancelled
        }
    );
    let before = h.goal_of();
    h.session.continue_run().unwrap();
    h.until(is_finished);
    // The goal is not restarted by `continue_run`.
    assert_eq!(h.goal_of(), before);
    assert_eq!(h.session.info().last_finish, Some(FinishReason::Done));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_verify_command_off_the_allowlist_never_runs() {
    let verify = probe("tick tick.txt");
    let mut h = open(turn("a.txt", "x\n"), REGISTRY, &[], |_| {});
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.goal_end();
    let goal = h.goal_of();
    assert_eq!(
        goal.state,
        GoalState::Failed {
            reason: GoalFailure::VerifyDenied
        }
    );
    assert_eq!(goal.iteration, 1);
    assert_eq!(goal.last_verify, None);
    assert!(!h.dir.path().join("tick.txt").exists(), "the command did not run");
    assert!(GoalFailure::VerifyDenied.to_string().contains("not approved"));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn the_user_is_asked_to_approve_the_verify_command() {
    // Deny.
    let verify = probe("tick tick.txt");
    let mut h = open(turn("a.txt", "x\n"), REGISTRY, &[], |c| c.approve_commands = true);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    let events = h.until(|e| matches!(e, SessionEvent::ApprovalRequested(_)));
    let Some(SessionEvent::ApprovalRequested(request)) = events.last().cloned() else {
        unreachable!()
    };
    assert_eq!(request.command, verify);
    assert_eq!(request.call_id, "goal-verify-1");
    h.session
        .respond_approval(request.run, request.id, ApprovalDecision::Deny)
        .unwrap();
    let events = h.goal_end();
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::ApprovalResolved {
            outcome: ApprovalOutcome::Denied,
            ..
        }
    )));
    assert_eq!(
        h.goal_of().state,
        GoalState::Failed {
            reason: GoalFailure::VerifyDenied
        }
    );
    assert!(!h.dir.path().join("tick.txt").exists());
    h.rt.block_on(h.session.shutdown());

    // Allow: the same command now runs and the goal passes.
    let verify = probe("check goal.ok");
    let mut h = open(turn("goal.ok", "pass\n"), REGISTRY, &[], |c| c.approve_commands = true);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    let events = h.until(|e| matches!(e, SessionEvent::ApprovalRequested(_)));
    let Some(SessionEvent::ApprovalRequested(request)) = events.last().cloned() else {
        unreachable!()
    };
    h.session
        .respond_approval(request.run, request.id, ApprovalDecision::Allow)
        .unwrap();
    h.goal_end();
    assert_eq!(h.goal_of().state, GoalState::Passed);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_cancel_while_the_approval_is_pending_stops_the_goal() {
    let verify = probe("tick tick.txt");
    let mut h = open(turn("a.txt", "x\n"), REGISTRY, &[], |c| c.approve_commands = true);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.until(|e| matches!(e, SessionEvent::ApprovalRequested(_)));
    assert!(h.session.cancel());
    let events = h.goal_end();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SessionEvent::ApprovalResolved { .. }))
    );
    assert_eq!(
        h.goal_of().state,
        GoalState::Stopped {
            reason: GoalStop::Cancelled
        }
    );
    assert!(!h.dir.path().join("tick.txt").exists());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_failing_agent_turn_fails_the_goal_with_its_reason() {
    let verify = probe("check goal.ok");
    let mut h = allowed(vec![Script::new().fail("provider exploded")], &verify);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.goal_end();
    let goal = h.goal_of();
    assert!(
        matches!(&goal.state, GoalState::Failed { reason: GoalFailure::AgentStopped(why) } if why.contains("provider exploded")),
        "{goal:?}"
    );
    assert_eq!(goal.last_verify, None);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn a_verify_command_that_cannot_finish_in_time_fails_the_goal() {
    let verify = probe("sleep 60000");
    let mut h = allowed(vec![Script::new().text("done").stop(StopReason::EndTurn)], &verify);
    let budgets = GoalBudgets {
        verify_timeout_ms: 300,
        ..GoalBudgets::iterations(5)
    };
    h.session.start_goal(spec(&verify, budgets)).unwrap();
    h.goal_end();
    assert_eq!(
        h.goal_of().state,
        GoalState::Failed {
            reason: GoalFailure::VerifyTimeout
        }
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn queued_prompts_wait_for_the_goal_and_a_steer_reaches_it() {
    let verify = probe("check goal.ok");
    let mut h = allowed(vec![Script::new().text("working").hang()], &verify);
    let run = h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.text("working");
    // The steer is accepted for the goal's current iteration (a hung stream never delivers it, so only the
    // acceptance is checked here).
    assert_eq!(h.session.steer("check the other file too").unwrap(), run);
    h.session.queue("follow up").unwrap();
    // A cancel ends the goal and holds the queue like any cancel.
    assert!(h.session.cancel());
    h.goal_end();
    assert!(h.session.info().queue_held);
    assert_eq!(h.session.queued().len(), 1);
    h.rt.block_on(h.session.shutdown());

    // Without a cancel: a queued prompt starts only after the goal has passed.
    let mut scripts = turn("goal.ok", "pass\n");
    scripts.push(Script::new().text("after the goal").stop(StopReason::EndTurn));
    let mut h = allowed(scripts, &verify);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    let id = h.session.queue("follow up").unwrap();
    let events = h.until(|e| matches!(e, SessionEvent::QueuedPromptStarted { .. }));
    assert!(matches!(events.last(), Some(SessionEvent::QueuedPromptStarted { id: started, .. }) if *started == id));
    assert_eq!(
        h.goal_of().state,
        GoalState::Passed,
        "the goal was over before the queue started"
    );
    h.until(is_finished);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn start_goal_refuses_with_typed_errors() {
    let verify = probe("check goal.ok");
    let mut h = allowed(vec![Script::new().text("working").hang()], &verify);
    let ok = spec(&verify, GoalBudgets::iterations(2));

    assert_eq!(
        h.session
            .start_goal(GoalSpec::new("", &verify, GoalBudgets::iterations(1))),
        Err(GoalError::EmptyGoal)
    );
    assert_eq!(
        h.session
            .start_goal(GoalSpec::new("g", "  ", GoalBudgets::iterations(1))),
        Err(GoalError::EmptyVerify)
    );
    assert_eq!(
        h.session
            .start_goal(GoalSpec::new("g", &verify, GoalBudgets::default())),
        Err(GoalError::NoBudget)
    );
    assert!(matches!(
        h.session
            .start_goal(GoalSpec::new("g", &verify, GoalBudgets::iterations(0))),
        Err(GoalError::InvalidBudget { .. })
    ));
    assert_eq!(h.session.goal(), None);
    assert_eq!(h.session.stop_goal(), Err(GoalError::NotRunning));
    assert_eq!(h.session.snapshot().runs.len(), 0, "a refused goal starts nothing");

    h.session.set_mode(Mode::Plan).unwrap();
    assert_eq!(h.session.start_goal(ok.clone()), Err(GoalError::PlanMode));
    h.session.set_mode(Mode::Build).unwrap();

    h.session.start_goal(ok.clone()).unwrap();
    h.text("working");
    assert_eq!(h.session.start_goal(ok.clone()), Err(GoalError::Busy));
    assert!(h.session.cancel());
    h.goal_end();
    h.rt.block_on(h.session.shutdown());
    assert_eq!(h.session.start_goal(ok), Err(GoalError::Closed));
}

#[test]
fn a_running_goal_resumes_stopped_and_is_never_restarted() {
    let verify = probe("check goal.ok");
    let mut h = allowed(vec![Script::new().text("working").hang()], &verify);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    h.text("working");
    let snapshot = h.session.snapshot();
    assert!(snapshot.goal.as_ref().unwrap().state.is_running());

    // The goal rides through JSON and SQLite.
    let decoded: SessionSnapshot = serde_json::from_str(&serde_json::to_string(&snapshot).unwrap()).unwrap();
    assert_eq!(decoded.goal, snapshot.goal);
    let db_dir = tempfile::tempdir().unwrap();
    let store = SqliteChatStore::open(db_dir.path().join("chats.db")).unwrap();
    store.save_snapshot(&snapshot).unwrap();
    let loaded = store.load_snapshot(&snapshot.session_id).unwrap().unwrap();
    assert_eq!(loaded.goal, snapshot.goal);

    // A stored chat shows the goal as stopped, not running, without resuming it.
    let view = ChatView::from_snapshot(&loaded);
    assert_eq!(
        view.goal.as_ref().unwrap().state,
        GoalState::Stopped {
            reason: GoalStop::Restart
        }
    );

    let root = h.dir.path().to_path_buf();
    let fresh = ScriptedProvider::new(vec![Script::new().text("should never be asked").build()]);
    h.rt.block_on(h.session.shutdown());
    let (session, events) =
        h.rt.block_on(Session::resume(
            config(&root, &fresh, REGISTRY),
            h.rt.handle().clone(),
            loaded,
            None,
        ))
        .unwrap();
    h.session = session;
    h.events = events;
    let events = h.until(|e| matches!(e, SessionEvent::GoalChanged { .. }));
    assert!(matches!(events[0], SessionEvent::Resumed { .. }), "{events:#?}");
    let Some(SessionEvent::GoalChanged { goal }) = events.last().cloned() else {
        unreachable!()
    };
    assert_eq!(
        goal.state,
        GoalState::Stopped {
            reason: GoalStop::Restart
        }
    );
    assert_eq!(goal.iteration, 1);
    assert_eq!(h.session.goal(), Some(goal.clone()));

    // Nothing restarted: idle, no request, the interrupted prompt waits in a held queue.
    std::thread::sleep(Duration::from_millis(100));
    let info = h.session.info();
    assert_eq!(info.running, None);
    assert!(info.queue_held);
    assert!(fresh.requests().is_empty());
    assert_eq!(h.session.stop_goal(), Err(GoalError::NotRunning));
    assert_eq!(h.session.snapshot().goal, Some(goal));
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn an_old_snapshot_without_a_goal_loads() {
    let verify = probe("check goal.ok");
    let h = allowed(vec![], &verify);
    let mut value = serde_json::to_value(h.session.snapshot()).unwrap();
    assert!(value.get("goal").is_none(), "no goal is not written");
    value.as_object_mut().unwrap().remove("goal");
    let old: SessionSnapshot = serde_json::from_value(value).unwrap();
    assert_eq!(old.goal, None);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn the_reducer_keeps_a_goal_row() {
    let verify = probe("check goal.ok");
    let mut scripts = turn("a.txt", "x\n");
    scripts.extend(turn("goal.ok", "pass\n"));
    let mut h = allowed(scripts, &verify);
    let mut view = ChatView::new("mock-a");
    assert_eq!(view.goal, None);
    h.session.start_goal(spec(&verify, GoalBudgets::iterations(5))).unwrap();
    for event in h.goal_end() {
        apply(&mut view, &event);
    }
    assert_eq!(view.goal, Some(h.goal_of()));
    assert_eq!(view.goal.as_ref().unwrap().state, GoalState::Passed);
    assert_eq!(view.run_state, Some(RunState::Finished));
    h.rt.block_on(h.session.shutdown());
}
