//! Session undo restores workspace bytes and publishes the full change projection.
//!
//! Paths in these tests are workspace-relative with `/`. The backslash form is only
//! an undo argument, so the same assertions run on Windows and Unix.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_agent::{
    AgentEvent, FinishReason,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{
    ChangeKind, ConflictReason, HostConfig, Session, SessionEvent, SessionEvents, UndoFailure, UndoneAction,
};
use mc_tokens::ModelRegistry;
use serde_json::json;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock]\nprovider = \"prov\"\n";
const WAIT: Duration = Duration::from_secs(20);

const KEEP: &[u8] = b"alpha\n";
const GONE: &[u8] = b"delete-me\n";
const MOVED: &[u8] = b"moved\n";
const OTHER: &[u8] = b"other\n";

struct Opened {
    rt: Runtime,
    session: Session,
    events: SessionEvents,
    root: PathBuf,
    dir: tempfile::TempDir,
}

fn tag_for(bytes: &[u8]) -> String {
    mc_store::mint_tag(bytes, |_| None).tag.to_string()
}

fn edit_args(input: &str) -> String {
    json!({ "input": input }).to_string()
}

fn write_args(path: &str, content: &str) -> String {
    json!({ "path": path, "content": content }).to_string()
}

fn open(scripts: Vec<Script>) -> Opened {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    let scripted = provider.clone();
    config.providers = Arc::new(move |_| Ok(scripted.clone()));
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    Opened {
        root: dir.path().to_path_buf(),
        dir,
        rt,
        session,
        events,
    }
}

impl Opened {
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
        let reason = match seen.last() {
            Some(SessionEvent::Agent {
                event: AgentEvent::Finished(summary),
                ..
            }) => summary.reason.clone(),
            _ => unreachable!("until stops on Finished"),
        };
        (seen, reason)
    }

    /// Every queued event except the detached `ChatTitled`, which may arrive at any point after `Finished`.
    fn drain(&mut self) -> Vec<SessionEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if !matches!(event, SessionEvent::ChatTitled { .. }) {
                out.push(event);
            }
        }
        out
    }

    /// The next queued event, skipping the detached `ChatTitled`.
    fn next_event(&mut self) -> SessionEvent {
        loop {
            let event = self.events.try_recv().expect("an event is queued");
            if !matches!(event, SessionEvent::ChatTitled { .. }) {
                return event;
            }
        }
    }
}

fn ws(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |path, part| path.join(part))
}

fn disk(root: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(ws(root, rel)).unwrap_or_else(|error| panic!("read {rel}: {error}"))
}

fn changes_of(events: &[SessionEvent]) -> Vec<&SessionEvent> {
    events
        .iter()
        .filter(|event| matches!(event, SessionEvent::ChangesUpdated { .. }))
        .collect()
}

fn tool_rows(events: &[SessionEvent]) -> Vec<(String, bool, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEvent::Agent {
                event: AgentEvent::ToolResult { id, is_error, text, .. },
                ..
            } => Some((id.clone(), *is_error, text.clone())),
            _ => None,
        })
        .collect()
}

fn assert_followed_by_projection(events: &[SessionEvent], call_id: &str) {
    let position = events
        .iter()
        .position(|event| {
            matches!(
                event,
                SessionEvent::Agent {
                    event: AgentEvent::ToolResult { id, is_error: false, .. },
                    ..
                } if id == call_id
            )
        })
        .unwrap_or_else(|| panic!("missing successful tool result {call_id}"));
    match &events[position + 1] {
        SessionEvent::ChangesUpdated {
            call_id: event_id,
            changes,
            ..
        } => {
            assert_eq!(event_id, call_id);
            assert!(
                changes.iter().any(|change| change.call_id == call_id),
                "projection omitted {call_id}"
            );
        }
        other => panic!("{call_id} was not followed by ChangesUpdated, saw {other:?}"),
    }
}

#[test]
fn undo_restores_modify_add_delete_and_rename() {
    let keep_tag = tag_for(KEEP);
    let gone_tag = tag_for(GONE);
    let move_tag = tag_for(MOVED);
    let modify = format!("[keep.txt#{keep_tag}]\nPUT 1.=1:\n+BETA\n");
    let delete = format!("[gone.txt#{gone_tag}]\nREM\n");
    let rename = format!("[move.txt#{move_tag}]\nMV nested/moved.txt\n");
    let mut opened = open(vec![
        Script::new()
            .call("r-keep", "read", r#"{"path":"keep.txt"}"#)
            .call("r-gone", "read", r#"{"path":"gone.txt"}"#)
            .call("r-move", "read", r#"{"path":"move.txt"}"#)
            .stop(StopReason::ToolUse),
        Script::new()
            .call("e-mod", "edit", &edit_args(&modify))
            .call("e-del", "edit", &edit_args(&delete))
            .call("e-ren", "edit", &edit_args(&rename))
            .call("w-add", "write", &write_args("added.txt", "brand new\n"))
            .stop(StopReason::ToolUse),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    std::fs::write(opened.root.join("keep.txt"), KEEP).unwrap();
    std::fs::write(opened.root.join("gone.txt"), GONE).unwrap();
    std::fs::write(opened.root.join("move.txt"), MOVED).unwrap();

    let run = opened.session.prompt("edit the files").unwrap();
    let (events, reason) = opened.finish();
    assert_eq!(reason, FinishReason::Done);
    for (id, is_error, text) in tool_rows(&events) {
        assert!(!is_error, "{id}: {text}");
    }
    let updated = changes_of(&events);
    let ids: Vec<&str> = updated
        .iter()
        .map(|event| match event {
            SessionEvent::ChangesUpdated {
                call_id,
                run: event_run,
                ..
            } => {
                assert_eq!(*event_run, run);
                call_id.as_str()
            }
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(ids, ["e-mod", "e-del", "e-ren", "w-add"]);
    for id in ["e-mod", "e-del", "e-ren", "w-add"] {
        assert_followed_by_projection(&events, id);
    }
    match updated.last().unwrap() {
        SessionEvent::ChangesUpdated { changes, .. } => {
            assert_eq!(changes.len(), 4);
            assert_eq!(changes, &opened.session.uncommitted_changes());
        }
        _ => unreachable!(),
    }
    assert_eq!(disk(&opened.root, "keep.txt"), b"BETA\n");
    assert!(!opened.root.join("gone.txt").exists());
    assert_eq!(disk(&opened.root, "nested/moved.txt"), MOVED);
    assert!(!opened.root.join("move.txt").exists());
    assert_eq!(disk(&opened.root, "added.txt"), b"brand new\n");

    let renamed = opened
        .session
        .undo_path("e-ren", "nested\\moved.txt")
        .unwrap_or_else(|error| panic!("undo rename: {error}"));
    assert_eq!(renamed.undone.len(), 1);
    assert_eq!(renamed.undone[0].action, UndoneAction::RenamedBack);
    assert_eq!(renamed.undone[0].kind, ChangeKind::Renamed);
    assert_eq!(renamed.undone[0].old_path.as_deref(), Some("move.txt"));
    assert_eq!(renamed.undone[0].new_path.as_deref(), Some("nested/moved.txt"));
    assert!(renamed.restored_paths.iter().any(|path| path == "move.txt"));
    assert!(renamed.removed_paths.iter().any(|path| path == "nested/moved.txt"));
    assert_eq!(disk(&opened.root, "move.txt"), MOVED);
    assert!(!ws(&opened.root, "nested/moved.txt").exists());
    match opened.next_event() {
        SessionEvent::ChangesUpdated {
            run: event_run,
            call_id,
            changes,
        } => {
            assert_eq!(event_run, run);
            assert_eq!(call_id, "e-ren");
            assert_eq!(changes.len(), 3);
            assert!(changes.iter().all(|change| change.call_id != "e-ren"));
        }
        other => panic!("undo event: {other:?}"),
    }
    assert!(matches!(
        opened.session.undo_path("e-ren", "move.txt"),
        Err(UndoFailure::UnknownCall { .. })
    ));

    let deleted = opened
        .session
        .undo_call("e-del")
        .unwrap_or_else(|error| panic!("undo delete: {error}"));
    assert_eq!(deleted.undone[0].action, UndoneAction::Recreated);
    assert_eq!(deleted.undone[0].kind, ChangeKind::Deleted);
    assert_eq!(disk(&opened.root, "gone.txt"), GONE);

    let modified = opened
        .session
        .undo_call("e-mod")
        .unwrap_or_else(|error| panic!("undo modify: {error}"));
    assert_eq!(modified.undone[0].action, UndoneAction::Restored);
    assert_eq!(modified.undone[0].kind, ChangeKind::Modified);
    assert_eq!(modified.restored_paths, ["keep.txt"]);
    assert_eq!(disk(&opened.root, "keep.txt"), KEEP);

    let added = opened
        .session
        .undo_call("w-add")
        .unwrap_or_else(|error| panic!("undo add: {error}"));
    assert_eq!(added.undone[0].action, UndoneAction::Deleted);
    assert_eq!(added.undone[0].kind, ChangeKind::Added);
    assert_eq!(added.removed_paths, ["added.txt"]);
    assert!(!opened.root.join("added.txt").exists());
    assert!(opened.session.uncommitted_changes().is_empty());
    let tail = std::iter::once(opened.next_event())
        .chain(opened.drain())
        .collect::<Vec<_>>();
    match &tail[0] {
        SessionEvent::ChangesUpdated { changes, call_id, .. } => {
            assert_eq!(call_id, "e-del");
            assert_eq!(changes.len(), 2);
        }
        other => panic!("expected the delete event next, saw {other:?}"),
    }
    match tail.last().unwrap() {
        SessionEvent::ChangesUpdated { changes, call_id, .. } => {
            assert_eq!(call_id, "w-add");
            assert!(changes.is_empty());
        }
        other => panic!("expected the add undo event last, saw {other:?}"),
    }
    assert!(matches!(
        opened.session.undo_call("w-add"),
        Err(UndoFailure::UnknownCall { call_id }) if call_id == "w-add"
    ));
    assert!(!opened.root.join("added.txt").exists());
    assert!(opened.drain().is_empty(), "a refused undo emits nothing");
    opened.rt.block_on(opened.session.shutdown());
    let _ = opened.dir;
}

#[test]
fn conflict_restores_nothing_including_sibling_files() {
    let keep_tag = tag_for(KEEP);
    let gone_tag = tag_for(GONE);
    let other_tag = tag_for(OTHER);
    let both = format!(
        "[keep.txt#{keep_tag}]\nPUT 1.=1:\n+CHANGED\n[gone.txt#{gone_tag}]\nREM\n[other.txt#{other_tag}]\nPUT 1.=1:\n+OTHER\n"
    );
    let mut opened = open(vec![
        Script::new()
            .call("r-keep", "read", r#"{"path":"keep.txt"}"#)
            .call("r-gone", "read", r#"{"path":"gone.txt"}"#)
            .call("r-other", "read", r#"{"path":"other.txt"}"#)
            .stop(StopReason::ToolUse),
        Script::new()
            .call("e-both", "edit", &edit_args(&both))
            .call("w-extra", "write", &write_args("extra.txt", "extra\n"))
            .stop(StopReason::ToolUse),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    std::fs::write(opened.root.join("keep.txt"), KEEP).unwrap();
    std::fs::write(opened.root.join("gone.txt"), GONE).unwrap();
    std::fs::write(opened.root.join("other.txt"), OTHER).unwrap();
    opened.session.prompt("change three files").unwrap();
    let (events, reason) = opened.finish();
    assert_eq!(reason, FinishReason::Done);
    for (id, is_error, text) in tool_rows(&events) {
        assert!(!is_error, "{id}: {text}");
    }
    assert_eq!(disk(&opened.root, "keep.txt"), b"CHANGED\n");
    assert_eq!(disk(&opened.root, "other.txt"), b"OTHER\n");
    assert!(!opened.root.join("gone.txt").exists());
    assert_eq!(disk(&opened.root, "extra.txt"), b"extra\n");
    let before = opened.session.uncommitted_changes();
    assert_eq!(before.len(), 4);

    std::fs::write(opened.root.join("keep.txt"), b"manual\n").unwrap();
    opened.drain();
    let expected_hash = before
        .iter()
        .find(|change| change.new_path.as_deref() == Some("keep.txt"))
        .unwrap()
        .after
        .as_ref()
        .unwrap()
        .hash64;
    let failure = opened.session.undo_call("e-both").unwrap_err();
    match failure {
        UndoFailure::Conflict { conflicts } => {
            assert_eq!(conflicts.len(), 1, "{conflicts:?}");
            assert_eq!(conflicts[0].path, "keep.txt");
            assert_eq!(conflicts[0].call_id, "e-both");
            match &conflicts[0].reason {
                ConflictReason::ModifiedExternally {
                    expected_hash64,
                    actual_hash64,
                    ..
                } => {
                    assert_eq!(*expected_hash64, expected_hash);
                    assert_ne!(*actual_hash64, expected_hash);
                }
                other => panic!("conflict reason: {other}"),
            }
        }
        other => panic!("expected a conflict, got {other}"),
    }
    assert_eq!(disk(&opened.root, "keep.txt"), b"manual\n");
    assert_eq!(disk(&opened.root, "other.txt"), b"OTHER\n", "sibling was restored");
    assert!(!opened.root.join("gone.txt").exists(), "deleted sibling was restored");
    assert_eq!(disk(&opened.root, "extra.txt"), b"extra\n");
    assert_eq!(opened.session.uncommitted_changes().len(), 4);
    assert!(opened.drain().is_empty(), "a conflict emits nothing");

    assert!(matches!(
        opened.session.undo_call("missing"),
        Err(UndoFailure::UnknownCall { .. })
    ));
    assert!(matches!(
        opened.session.undo_path("e-both", "missing.txt"),
        Err(UndoFailure::UnknownPath { path, .. }) if path == "missing.txt"
    ));
    assert_eq!(disk(&opened.root, "other.txt"), b"OTHER\n");
    opened.rt.block_on(opened.session.shutdown());
}

#[test]
fn path_scoped_undo_leaves_unselected_and_conflicting_files() {
    let keep_tag = tag_for(KEEP);
    let gone_tag = tag_for(GONE);
    let other_tag = tag_for(OTHER);
    let both = format!(
        "[keep.txt#{keep_tag}]\nPUT 1.=1:\n+CHANGED\n[gone.txt#{gone_tag}]\nREM\n[other.txt#{other_tag}]\nPUT 1.=1:\n+OTHER\n"
    );
    let mut opened = open(vec![
        Script::new()
            .call("r-keep", "read", r#"{"path":"keep.txt"}"#)
            .call("r-gone", "read", r#"{"path":"gone.txt"}"#)
            .call("r-other", "read", r#"{"path":"other.txt"}"#)
            .stop(StopReason::ToolUse),
        Script::new()
            .call("e-both", "edit", &edit_args(&both))
            .call("w-extra", "write", &write_args("extra.txt", "extra\n"))
            .stop(StopReason::ToolUse),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    std::fs::write(opened.root.join("keep.txt"), KEEP).unwrap();
    std::fs::write(opened.root.join("gone.txt"), GONE).unwrap();
    std::fs::write(opened.root.join("other.txt"), OTHER).unwrap();
    let run = opened.session.prompt("change three files").unwrap();
    let (events, reason) = opened.finish();
    assert_eq!(reason, FinishReason::Done);
    for (id, is_error, text) in tool_rows(&events) {
        assert!(!is_error, "{id}: {text}");
    }
    std::fs::write(opened.root.join("keep.txt"), b"manual\n").unwrap();
    opened.drain();

    let other = opened
        .session
        .undo_path("e-both", "other.txt")
        .unwrap_or_else(|error| panic!("undo other: {error}"));
    assert_eq!(other.undone[0].action, UndoneAction::Restored);
    assert_eq!(disk(&opened.root, "other.txt"), OTHER);
    let gone = opened
        .session
        .undo_path("e-both", "gone.txt")
        .unwrap_or_else(|error| panic!("undo gone: {error}"));
    assert_eq!(gone.undone[0].action, UndoneAction::Recreated);
    assert_eq!(disk(&opened.root, "gone.txt"), GONE);
    assert_eq!(disk(&opened.root, "keep.txt"), b"manual\n");
    assert_eq!(disk(&opened.root, "extra.txt"), b"extra\n");

    let failure = opened.session.undo_path("e-both", "keep.txt").unwrap_err();
    assert!(
        matches!(failure, UndoFailure::Conflict { ref conflicts } if conflicts.len() == 1 && conflicts[0].path == "keep.txt")
    );
    assert_eq!(disk(&opened.root, "keep.txt"), b"manual\n");
    assert_eq!(disk(&opened.root, "other.txt"), OTHER);
    assert_eq!(disk(&opened.root, "gone.txt"), GONE);
    assert_eq!(disk(&opened.root, "extra.txt"), b"extra\n");
    let left = opened.session.uncommitted_changes();
    assert_eq!(left.len(), 2);
    assert!(
        left.iter()
            .any(|change| change.call_id == "e-both" && change.new_path.as_deref() == Some("keep.txt"))
    );
    assert!(left.iter().any(|change| change.call_id == "w-extra"));

    let events = opened.drain();
    let updated = changes_of(&events);
    assert_eq!(updated.len(), 2, "only the two successful path undos emit: {events:#?}");
    match updated[1] {
        SessionEvent::ChangesUpdated {
            run: event_run,
            call_id,
            changes,
        } => {
            assert_eq!(*event_run, run);
            assert_eq!(call_id, "e-both");
            assert_eq!(changes.len(), 2);
        }
        _ => unreachable!(),
    }
    opened.rt.block_on(opened.session.shutdown());
}

#[test]
fn failed_write_emits_no_change_event() {
    let mut opened = open(vec![
        Script::new()
            .call("w-deny", "write", &write_args("stay.txt", "nope\n"))
            .stop(StopReason::ToolUse),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]);
    std::fs::write(opened.root.join("stay.txt"), b"stay\n").unwrap();
    opened.session.prompt("overwrite unread").unwrap();
    let (events, reason) = opened.finish();
    assert_eq!(reason, FinishReason::Done);
    let rows = tool_rows(&events);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1, "the unread overwrite should fail: {}", rows[0].2);
    assert!(changes_of(&events).is_empty());
    assert!(opened.session.uncommitted_changes().is_empty());
    assert_eq!(disk(&opened.root, "stay.txt"), b"stay\n");
    opened.rt.block_on(opened.session.shutdown());
}

#[test]
fn undo_is_refused_while_a_run_is_in_flight_and_after_close() {
    let mut opened = open(vec![
        Script::new()
            .call("w1", "write", &write_args("made.txt", "hi\n"))
            .stop(StopReason::ToolUse),
        Script::new().text("ok").stop(StopReason::EndTurn),
        Script::new().text("working").hang(),
    ]);
    let first = opened.session.prompt("create made.txt").unwrap();
    let (events, reason) = opened.finish();
    assert_eq!(reason, FinishReason::Done);
    assert_followed_by_projection(&events, "w1");
    assert_eq!(disk(&opened.root, "made.txt"), b"hi\n");
    opened.drain();

    let second = opened.session.prompt("hang").unwrap();
    assert_eq!(second, first + 1);
    assert_eq!(
        opened.session.undo_call("w1").unwrap_err(),
        UndoFailure::RunInFlight { run: second }
    );
    assert!(matches!(
        opened.session.undo_call("missing"),
        Err(UndoFailure::RunInFlight { run }) if run == second
    ));
    assert_eq!(disk(&opened.root, "made.txt"), b"hi\n");
    assert_eq!(opened.session.uncommitted_changes().len(), 1);

    assert!(opened.session.cancel());
    let (_, reason) = opened.finish();
    assert_eq!(reason, FinishReason::Interrupted);
    opened.drain();
    let undone = opened
        .session
        .undo_call("w1")
        .unwrap_or_else(|error| panic!("undo after the run: {error}"));
    assert_eq!(undone.undone[0].action, UndoneAction::Deleted);
    assert!(!opened.root.join("made.txt").exists());
    assert!(opened.session.uncommitted_changes().is_empty());

    opened.rt.block_on(opened.session.shutdown());
    assert_eq!(opened.session.undo_call("w1").unwrap_err(), UndoFailure::Closed);
    assert_eq!(
        opened.session.undo_path("w1", "made.txt").unwrap_err(),
        UndoFailure::Closed
    );
}
