//! `implement` subagent tasks: an isolated workspace, apply and undo, discard, steering and task history across
//! resume. Scripted provider; the git cases use a real temporary repository and are skipped without git.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_llm::StopReason;
use mc_runtime::{
    HostConfig, MemorySnapshotStore, ModelRegistry, Session, SessionEvent, SessionEvents, SessionOptions,
    SessionSnapshotStore, SqliteChatStore, TaskError, TaskEvent, TaskPhase, TaskRole, TaskStart, TaskWorkspace,
    UndoneAction, WorkspaceKind, WorkspaceState,
};
use serde_json::json;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock]\nprovider = \"prov\"\n";
const WAIT: Duration = Duration::from_secs(30);

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A workspace with `hello.txt`, as a git repository with one commit when `git_repo` (`None` without git).
fn workspace(git_repo: bool) -> Option<tempfile::TempDir> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hello.txt"), "hello\n").unwrap();
    if git_repo {
        let ok = git(dir.path(), &["init", "-q"])
            && git(dir.path(), &["add", "-A"])
            && git(dir.path(), &["commit", "-q", "-m", "init"]);
        if !ok {
            eprintln!("git is not usable here; skipping the git case");
            return None;
        }
    }
    Some(dir)
}

fn write_call(id: &str, path: &str, content: &str) -> Script {
    Script::new()
        .call(id, "write", &json!({ "path": path, "content": content }).to_string())
        .stop(StopReason::ToolUse)
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
}

struct H {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    seen: Vec<SessionEvent>,
    provider: Arc<ScriptedProvider>,
}

fn config(root: &Path, provider: &Arc<ScriptedProvider>) -> HostConfig {
    let mut config = HostConfig::new(root, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    let provider = provider.clone();
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    config
}

fn open(root: &Path, scripts: Vec<Script>, store: Option<Arc<dyn SessionSnapshotStore>>, id: &str) -> H {
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let rt = Runtime::new().unwrap();
    let options = SessionOptions {
        id: Some(id.into()),
        store,
        title_generator: None,
    };
    let (session, events) = rt
        .block_on(Session::open_with(
            config(root, &provider),
            rt.handle().clone(),
            options,
        ))
        .unwrap();
    H {
        rt,
        session,
        events,
        seen: Vec::new(),
        provider,
    }
}

fn is_phase(event: &SessionEvent, task: &str, phase: TaskPhase) -> bool {
    matches!(event, SessionEvent::Task { task_id, event: TaskEvent::Record(r) }
        if task_id == task && r.phase == phase && r.kind == mc_task_history::RecordKind::Transition)
}

impl H {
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
        self.until(move |e| is_phase(e, &task, phase));
    }

    fn start(&self, role: TaskRole, brief: &str) -> String {
        self.session.start_task(TaskStart::new(role, brief)).unwrap()
    }

    fn workspace(&self, id: &str) -> TaskWorkspace {
        self.session
            .tasks()
            .into_iter()
            .find(|t| t.task_id == id)
            .and_then(|t| t.workspace)
            .expect("workspace")
    }

    /// Runs one implement task that writes `new.txt` and overwrites `hello.txt`, and waits for it.
    fn implement(&mut self) -> String {
        let id = self.start(TaskRole::Implement, "add new.txt and change hello.txt");
        self.until_phase(&id, TaskPhase::Succeeded);
        id
    }
}

fn two_writes() -> Vec<Script> {
    vec![
        write_call("w1", "new.txt", "brand new\n"),
        Script::new()
            .call("r1", "read", r#"{"path":"hello.txt"}"#)
            .stop(StopReason::ToolUse),
        write_call("w2", "hello.txt", "hello world\n"),
        done("added new.txt and changed hello.txt"),
    ]
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.replace(char::from(13), ""))
}

#[test]
fn implement_writes_only_inside_its_workspace() {
    for git_repo in [false, true] {
        let Some(dir) = workspace(git_repo) else { continue };
        let mut scripts = vec![write_call("w0", "../escape.txt", "nope\n")];
        scripts.extend(two_writes());
        let mut h = open(dir.path(), scripts, None, "impl-a");
        let id = h.implement();
        let ws = h.workspace(&id);
        assert_eq!(
            ws.kind,
            if git_repo {
                WorkspaceKind::Git
            } else {
                WorkspaceKind::Scratch
            }
        );
        assert_eq!(ws.state, WorkspaceState::Pending);
        assert_eq!(ws.branch.is_some() || ws.base_commit.is_some(), git_repo);
        assert_ne!(ws.path, dir.path());
        assert_eq!(read(&ws.path.join("new.txt")).as_deref(), Some("brand new\n"));
        assert_eq!(read(&ws.path.join("hello.txt")).as_deref(), Some("hello world\n"));
        // The parent is untouched; the escape attempt landed nowhere.
        assert_eq!(read(&dir.path().join("hello.txt")).as_deref(), Some("hello\n"));
        assert!(!dir.path().join("new.txt").exists());
        assert!(!dir.path().parent().unwrap().join("escape.txt").exists());
        assert!(!ws.path.parent().unwrap().join("escape.txt").exists());
        let paths: Vec<_> = ws.files.iter().map(|f| (f.path.as_str(), f.status)).collect();
        assert_eq!(paths, [("new.txt", "added"), ("hello.txt", "modified")]);
        assert!(ws.diff_summary.starts_with("2 files changed"), "{}", ws.diff_summary);
        assert_eq!(h.session.kept_task_workspaces().len(), 1);
        assert!(h.seen.iter().any(|e| matches!(
            e,
            SessionEvent::Task { event: TaskEvent::Workspace(w), .. } if w.state == WorkspaceState::Pending
        )));
        h.rt.block_on(h.session.shutdown());
        h.session.discard_task(&id).unwrap();
    }
}

#[test]
fn apply_brings_changes_in_and_undo_takes_them_back() {
    for git_repo in [false, true] {
        let Some(dir) = workspace(git_repo) else { continue };
        let mut h = open(dir.path(), two_writes(), None, "impl-b");
        let id = h.implement();
        let report = h.session.apply_task(&id).unwrap();
        assert_eq!(report.call_id, format!("apply-{id}"));
        assert_eq!(report.files.len(), 2);
        assert_eq!(read(&dir.path().join("new.txt")).as_deref(), Some("brand new\n"));
        assert_eq!(read(&dir.path().join("hello.txt")).as_deref(), Some("hello world\n"));
        assert_eq!(h.workspace(&id).state, WorkspaceState::Applied);
        let changes = h.session.uncommitted_changes();
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|c| c.call_id == report.call_id));
        assert!(
            h.events_have_changes_updated(),
            "apply publishes ChangesUpdated: {:#?}",
            h.seen
        );

        assert_eq!(h.session.apply_task(&id), Err(TaskError::AlreadyApplied(id.clone())));

        let undone = h.session.undo_call(&report.call_id).unwrap();
        assert!(undone.undone.iter().any(|u| u.action == UndoneAction::Deleted));
        assert!(!dir.path().join("new.txt").exists());
        assert_eq!(read(&dir.path().join("hello.txt")).as_deref(), Some("hello\n"));
        assert!(h.session.uncommitted_changes().is_empty());

        let path = h.workspace(&id).path;
        h.rt.block_on(h.session.shutdown());
        assert!(!path.exists(), "an applied workspace is removed at shutdown");
    }
}

impl H {
    fn events_have_changes_updated(&mut self) -> bool {
        while let Ok(event) = self.events.try_recv() {
            self.seen.push(event);
        }
        self.seen
            .iter()
            .any(|e| matches!(e, SessionEvent::ChangesUpdated { call_id, .. } if call_id.starts_with("apply-")))
    }
}

#[test]
fn apply_refuses_when_the_parent_file_changed() {
    let dir = workspace(false).unwrap();
    let mut h = open(dir.path(), two_writes(), None, "impl-c");
    let id = h.implement();
    std::fs::write(dir.path().join("hello.txt"), "edited meanwhile\n").unwrap();
    assert_eq!(
        h.session.apply_task(&id),
        Err(TaskError::Conflict {
            paths: vec!["hello.txt".into()]
        })
    );
    assert!(!dir.path().join("new.txt").exists(), "nothing is written on a conflict");
    assert_eq!(h.workspace(&id).state, WorkspaceState::Pending);
    std::fs::write(dir.path().join("hello.txt"), "hello\n").unwrap();
    h.session.apply_task(&id).unwrap();
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn discard_removes_the_workspace() {
    for git_repo in [false, true] {
        let Some(dir) = workspace(git_repo) else { continue };
        let mut h = open(dir.path(), two_writes(), None, "impl-d");
        let id = h.implement();
        let path = h.workspace(&id).path;
        assert!(path.exists());
        h.session.discard_task(&id).unwrap();
        assert!(!path.exists());
        assert_eq!(h.workspace(&id).state, WorkspaceState::Discarded);
        assert!(h.session.kept_task_workspaces().is_empty());
        assert_eq!(
            h.session.discard_task(&id),
            Err(TaskError::AlreadyDiscarded(id.clone()))
        );
        assert_eq!(h.session.apply_task(&id), Err(TaskError::AlreadyDiscarded(id.clone())));
        assert!(!dir.path().join("new.txt").exists());
        if git_repo {
            let listing = Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["worktree", "list", "--porcelain"])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&listing.stdout).replace('\\', "/");
            assert!(!text.contains("mc-tasks"), "{text}");
        }
        h.rt.block_on(h.session.shutdown());
    }
}

#[test]
fn unapplied_results_survive_shutdown_and_resume_through_both_stores() {
    for use_sqlite in [false, true] {
        let dir = workspace(false).unwrap();
        let store: Arc<dyn SessionSnapshotStore> = if use_sqlite {
            Arc::new(SqliteChatStore::open_in_memory().unwrap())
        } else {
            Arc::new(MemorySnapshotStore::new())
        };
        let mut h = open(dir.path(), two_writes(), Some(store.clone()), "impl-e");
        let id = h.implement();
        let path = h.workspace(&id).path;
        h.rt.block_on(h.session.shutdown());
        assert!(path.exists(), "an unapplied workspace is kept at shutdown");
        let saved = store.load_snapshot("impl-e").unwrap().unwrap();
        assert_eq!(saved.tasks.len(), 1);
        drop(h);

        let provider = ScriptedProvider::new(Vec::new());
        let rt = Runtime::new().unwrap();
        let (session, _events) = rt
            .block_on(Session::resume_from_store(
                config(dir.path(), &provider),
                rt.handle().clone(),
                store.clone(),
                "impl-e",
            ))
            .unwrap();
        let tasks = session.tasks();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].latest.phase, TaskPhase::Succeeded);
        assert_eq!(tasks[0].report.as_deref(), Some("added new.txt and changed hello.txt"));
        assert_eq!(session.kept_task_workspaces().len(), 1);
        assert_eq!(
            session.task_history(&id).unwrap().last().unwrap().phase,
            TaskPhase::Succeeded
        );
        // The result is still applicable, and the workspace removable.
        session.apply_task(&id).unwrap();
        assert_eq!(read(&dir.path().join("new.txt")).as_deref(), Some("brand new\n"));
        session.discard_task(&id).unwrap();
        assert!(!path.exists());
        rt.block_on(session.shutdown());
    }
}

#[test]
fn a_running_task_comes_back_failed_as_interrupted() {
    for use_sqlite in [false, true] {
        let dir = workspace(false).unwrap();
        let store: Arc<dyn SessionSnapshotStore> = if use_sqlite {
            Arc::new(SqliteChatStore::open_in_memory().unwrap())
        } else {
            Arc::new(MemorySnapshotStore::new())
        };
        let mut h = open(dir.path(), vec![done("finished report")], Some(store.clone()), "hist");
        let id = h.start(TaskRole::Explore, "look around");
        h.until_phase(&id, TaskPhase::Succeeded);
        h.rt.block_on(h.session.shutdown());
        drop(h);

        // Make a second task look like the process stopped while it ran: queued, starting, running.
        let mut saved = store.load_snapshot("hist").unwrap().unwrap();
        assert_eq!(saved.tasks.len(), 1);
        let mut running = saved.tasks[0].clone();
        running.id = "task-2".into();
        running.report = None;
        running.rows.truncate(3);
        for (i, row) in running.rows.iter_mut().enumerate() {
            row.seq = 100 + i as u64;
            row.event_key = format!("task-2.{}", 100 + i);
        }
        assert_eq!(running.rows.last().unwrap().phase, "running");
        saved.tasks.push(running);
        saved.revision += 10;
        store.save_snapshot(&saved).unwrap();

        let provider = ScriptedProvider::new(Vec::new());
        let rt = Runtime::new().unwrap();
        let (session, mut events) = rt
            .block_on(Session::resume_from_store(
                config(dir.path(), &provider),
                rt.handle().clone(),
                store.clone(),
                "hist",
            ))
            .unwrap();
        let tasks = session.tasks();
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].latest.phase, TaskPhase::Succeeded);
        assert_eq!(tasks[0].report.as_deref(), Some("finished report"));
        assert_eq!(tasks[1].latest.phase, TaskPhase::Failed);
        assert!(tasks[1].latest.reason.as_deref().unwrap().contains("interrupted"));
        assert_eq!(tasks[1].report, None);
        let rows = session.task_history("task-2").unwrap();
        assert_eq!(rows.len(), 4);
        assert!(session.task_history(&id).unwrap().len() >= 4);
        // The interrupted row reaches the event stream too.
        let mut interrupted = false;
        let deadline = Instant::now() + WAIT;
        while !interrupted && Instant::now() < deadline {
            while let Ok(event) = events.try_recv() {
                interrupted |= is_phase(&event, "task-2", TaskPhase::Failed);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(interrupted);
        // New ids continue after the restored ones.
        assert_eq!(
            session.start_task(TaskStart::new(TaskRole::Explore, "again")),
            Ok("task-3".to_owned())
        );
        rt.block_on(session.shutdown());
    }
}

#[test]
fn typed_errors_for_unknown_running_and_wrong_role() {
    let dir = workspace(false).unwrap();
    let mut scripts = vec![Script::new().text("working").hang()];
    scripts.push(done("explored"));
    let mut h = open(dir.path(), scripts, None, "impl-f");
    let unknown = || TaskError::UnknownTask("task-9".into());
    assert_eq!(h.session.apply_task("task-9"), Err(unknown()));
    assert_eq!(h.session.discard_task("task-9"), Err(unknown()));
    assert_eq!(h.session.steer_task("task-9", "hi"), Err(unknown()));

    let id = h.start(TaskRole::Implement, "slow");
    h.until_phase(&id, TaskPhase::Running);
    assert_eq!(h.session.apply_task(&id), Err(TaskError::StillRunning(id.clone())));
    assert_eq!(h.session.discard_task(&id), Err(TaskError::StillRunning(id.clone())));
    assert_eq!(h.session.steer_task(&id, "  "), Err(TaskError::EmptySteer));
    let long = "x".repeat(mc_runtime::MAX_STEER_CHARS + 1);
    assert!(matches!(
        h.session.steer_task(&id, &long),
        Err(TaskError::SteerTooLong { .. })
    ));
    assert_eq!(h.session.cancel_task(&id), Ok(true));
    h.until_phase(&id, TaskPhase::Cancelled);
    // A cancelled task with no edits has nothing to apply and its workspace is already gone.
    assert_eq!(h.session.apply_task(&id), Err(TaskError::NothingToApply(id.clone())));
    assert_eq!(
        h.session.steer_task(&id, "late"),
        Err(TaskError::NotRunning(id.clone()))
    );

    let explore = h.start(TaskRole::Explore, "look");
    h.until_phase(&explore, TaskPhase::Succeeded);
    assert_eq!(
        h.session.apply_task(&explore),
        Err(TaskError::NotImplement(explore.clone()))
    );
    assert_eq!(
        h.session.discard_task(&explore),
        Err(TaskError::NotImplement(explore.clone()))
    );
    assert_eq!(
        h.session.steer_task(&explore, "late"),
        Err(TaskError::NotRunning(explore.clone()))
    );
    h.rt.block_on(h.session.shutdown());
    assert_eq!(h.session.apply_task(&id), Err(TaskError::Unavailable));
}

#[test]
fn a_failed_implement_task_can_only_be_discarded() {
    let dir = workspace(false).unwrap();
    let scripts = vec![write_call("w1", "partial.txt", "half\n"), Script::new().fail("boom")];
    let mut h = open(dir.path(), scripts, None, "impl-g");
    let id = h.start(TaskRole::Implement, "doomed");
    h.until_phase(&id, TaskPhase::Failed);
    let ws = h.workspace(&id);
    assert_eq!(ws.state, WorkspaceState::Pending, "partial work is kept for inspection");
    assert!(ws.path.join("partial.txt").exists());
    assert_eq!(h.session.apply_task(&id), Err(TaskError::NotSucceeded(id.clone())));
    h.session.discard_task(&id).unwrap();
    assert!(!ws.path.exists());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn an_implement_task_without_edits_leaves_nothing_behind() {
    let dir = workspace(false).unwrap();
    let mut h = open(dir.path(), vec![done("nothing to change")], None, "impl-h");
    let id = h.implement_quiet();
    let ws = h.workspace(&id);
    assert_eq!(ws.state, WorkspaceState::Clean);
    assert!(!ws.path.exists());
    assert_eq!(h.session.apply_task(&id), Err(TaskError::NothingToApply(id.clone())));
    h.rt.block_on(h.session.shutdown());
}

impl H {
    fn implement_quiet(&mut self) -> String {
        self.implement()
    }
}

#[test]
fn a_steer_reaches_the_child_at_its_next_turn() {
    let dir = workspace(false).unwrap();
    let slow_read = Script::new()
        .text("looking")
        .delay(Duration::from_millis(500))
        .call("r1", "read", r#"{"path":"hello.txt"}"#)
        .stop(StopReason::ToolUse);
    let mut h = open(dir.path(), vec![slow_read, done("seen")], None, "steer");
    let id = h.start(TaskRole::Explore, "read it");
    h.until_phase(&id, TaskPhase::Running);
    h.session.steer_task(&id, "focus on the greeting").unwrap();
    h.until_phase(&id, TaskPhase::Succeeded);
    let requests = format!("{:?}", h.provider.requests());
    assert!(
        requests.contains("focus on the greeting"),
        "the child never saw the steer: {requests}"
    );
    let history = h.session.task_history(&id).unwrap();
    assert!(
        history
            .iter()
            .any(|r| r.reason.as_deref() == Some("steer: focus on the greeting"))
    );
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn the_model_can_start_an_implement_task_and_steer_it() {
    let dir = workspace(false).unwrap();
    let parent_turn = Script::new()
        .call("c1", "task", r#"{"a":"start","brief":"edit","role":"implement"}"#)
        .call("c2", "task", r#"{"a":"steer","id":"task-1","text":"be quick"}"#)
        .call("c3", "task", r#"{"a":"steer","id":"task-1"}"#)
        .stop(StopReason::ToolUse);
    let child = vec![write_call("w1", "x.txt", "x\n"), done("wrote x")];
    let mut scripts = vec![parent_turn];
    scripts.extend(child);
    scripts.push(done("parent done"));
    let mut h = open(dir.path(), scripts, None, "tool");
    h.session.prompt("delegate").unwrap();
    h.until(|e| {
        matches!(
            e,
            SessionEvent::Agent {
                event: mc_agent::AgentEvent::Finished(_),
                ..
            }
        )
    });
    let results: Vec<(String, bool)> = h
        .seen
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Agent {
                event: mc_agent::AgentEvent::ToolResult {
                    name, text, is_error, ..
                },
                ..
            } if name == "task" => Some((text.clone(), *is_error)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 3, "{results:?}");
    assert_eq!(results[0], ("started task-1".to_owned(), false));
    // The child may already be done by the time the steer arrives; both outcomes are typed answers.
    assert!(
        results[1].0 == "task-1: steer sent" || results[1].0.contains("has ended"),
        "{}",
        results[1].0
    );
    assert!(results[2].1 && results[2].0.contains("needs text"), "{results:?}");
    h.rt.block_on(h.session.shutdown());
    let path: Option<PathBuf> = h
        .session
        .tasks()
        .first()
        .and_then(|t| t.workspace.as_ref())
        .map(|w| w.path.clone());
    if let Some(path) = path {
        let _ = h.session.discard_task("task-1");
        assert!(!path.exists());
    }
}
