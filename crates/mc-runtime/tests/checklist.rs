//! Session checklist: the `plan` tool, user edits, snapshot resume and Plan mode.

use std::time::{Duration, Instant};

use mc_agent::{
    AgentEvent,
    testing::{Script, ScriptedProvider},
};
use mc_llm::{Message, StopReason};
use mc_runtime::{
    ChecklistEdit, ChecklistError, ChecklistStatus, HostConfig, Mode, Session, SessionEvent, SessionEvents,
    SessionSnapshot,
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
    dir: tempfile::TempDir,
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
        dir,
    }
}

fn plan(id: &str, args: &str) -> Script {
    Script::new().call(id, "plan", args).stop(StopReason::ToolUse)
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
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
}

fn plan_result(events: &[SessionEvent]) -> Option<(usize, String, bool)> {
    events.iter().enumerate().find_map(|(index, event)| match event {
        SessionEvent::Agent {
            event: AgentEvent::ToolResult {
                name, text, is_error, ..
            },
            ..
        } if name == "plan" => Some((index, text.clone(), *is_error)),
        _ => None,
    })
}

fn checklist_at(events: &[SessionEvent]) -> Option<(usize, u64, Vec<String>)> {
    events.iter().enumerate().find_map(|(index, event)| match event {
        SessionEvent::ChecklistChanged { revision, items } => {
            Some((index, *revision, items.iter().map(|item| item.title.clone()).collect()))
        }
        _ => None,
    })
}

fn system_notes(messages: &[Message]) -> Vec<&str> {
    messages
        .iter()
        .filter_map(|message| match message {
            Message::System { content } => Some(content.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn plan_deltas_return_one_line_and_the_ui_event_follows() {
    let mut h = harness(vec![
        plan("p1", r#"{"add":["parse the grammar","write the walker"],"doing":1}"#),
        done("noted"),
        plan("p2", "{}"),
        done("same"),
    ]);
    h.session.prompt("draft the steps").unwrap();
    let events = h.finish();
    let (result_at, text, is_error) = plan_result(&events).unwrap();
    assert!(!is_error);
    assert_eq!(text, "plan: 1▶ 2·");
    assert!(!text.contains("parse the grammar"));
    let (changed_at, revision, titles) = checklist_at(&events).unwrap();
    assert!(changed_at > result_at, "ChecklistChanged follows the tool result");
    assert_eq!(revision, 3);
    assert_eq!(titles, ["parse the grammar", "write the walker"]);
    let view = h.session.checklist();
    assert_eq!(view.revision, 3);
    assert_eq!(view.render(), "1▶ parse the grammar\n2· write the walker");

    h.session.prompt("read it back").unwrap();
    let again = h.finish();
    let (_, text, is_error) = plan_result(&again).unwrap();
    assert!(!is_error);
    assert_eq!(text, "plan: 1▶ 2·");
    assert!(checklist_at(&again).is_none(), "an empty delta does not emit");
    assert_eq!(h.session.checklist().revision, 3);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn invalid_plan_ids_are_tool_errors() {
    let mut h = harness(vec![
        plan("bad", r#"{"done":[99]}"#),
        done("stopped"),
        plan("roll", r#"{"add":["keep"],"doing":99}"#),
        done("still"),
    ]);
    h.session.prompt("finish a missing row").unwrap();
    let events = h.finish();
    let (_, text, is_error) = plan_result(&events).unwrap();
    assert!(is_error);
    assert!(text.contains("unknown item 99"), "{text}");
    assert!(checklist_at(&events).is_none());
    assert_eq!(h.session.checklist().revision, 0);

    h.session.prompt("add and jump").unwrap();
    let events = h.finish();
    let (_, text, is_error) = plan_result(&events).unwrap();
    assert!(is_error, "{text}");
    assert!(checklist_at(&events).is_none());
    assert!(h.session.checklist().items.is_empty());
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn stale_revision_rejects_the_user_edit() {
    let mut h = harness(vec![]);
    let revision = h
        .session
        .edit_checklist(ChecklistEdit::Add { title: "keep".into() }, 0)
        .unwrap();
    assert_eq!(revision, 1);
    let seen = h.until(|event| matches!(event, SessionEvent::ChecklistChanged { .. }));
    assert!(matches!(
        seen.last(),
        Some(SessionEvent::ChecklistChanged { revision: 1, items }) if items.len() == 1
    ));
    let stale = h.session.edit_checklist(ChecklistEdit::Remove { id: 1 }, 0);
    assert_eq!(stale, Err(ChecklistError::StaleRevision { expected: 0, actual: 1 }));
    assert!(matches!(h.events.try_recv(), Err(TryRecvError::Empty)));
    assert_eq!(h.session.checklist().items.len(), 1);
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn user_edit_is_one_changed_row_note_on_the_next_request() {
    let mut h = harness(vec![done("ok"), Script::new().text("working").hang(), done("after")]);
    h.session
        .edit_checklist(ChecklistEdit::Add { title: "keep".into() }, 0)
        .unwrap();
    h.session
        .edit_checklist(
            ChecklistEdit::Add {
                title: "change me".into(),
            },
            1,
        )
        .unwrap();
    h.session
        .edit_checklist(
            ChecklistEdit::Rename {
                id: 2,
                title: "changed".into(),
            },
            2,
        )
        .unwrap();
    h.session.prompt("look at the list").unwrap();
    h.finish();
    let requests = h.provider.requests();
    let notes = system_notes(&requests[0].messages);
    assert_eq!(
        notes,
        ["checklist: 1· keep", "checklist: 2· change me", "checklist: 2· changed",]
    );
    assert!(!notes[2].contains("keep"));

    h.session.prompt("hold").unwrap();
    h.until(
        |event| matches!(event, SessionEvent::Agent { event: AgentEvent::TextDelta(text), .. } if text == "working"),
    );
    let revision = h
        .session
        .edit_checklist(
            ChecklistEdit::Add {
                title: "from the user".into(),
            },
            3,
        )
        .unwrap();
    assert_eq!(revision, 4);
    h.until(|event| matches!(event, SessionEvent::ChecklistChanged { revision: 4, .. }));
    assert!(h.session.cancel());
    h.finish();
    h.session.prompt("continue").unwrap();
    h.finish();
    let requests = h.provider.requests();
    let later = system_notes(&requests.last().unwrap().messages);
    assert!(later.contains(&"checklist: 3· from the user"), "{later:?}");
    h.rt.block_on(h.session.shutdown());
}

#[test]
fn snapshot_round_trip_resumes_order_and_blocked_rows() {
    let h = harness(vec![done("seen")]);
    for (revision, title) in [(0, "alpha row"), (1, "beta row"), (2, "gamma row")] {
        h.session
            .edit_checklist(ChecklistEdit::Add { title: title.into() }, revision)
            .unwrap();
    }
    h.session
        .edit_checklist(ChecklistEdit::Reorder { ids: vec![3, 1, 2] }, 3)
        .unwrap();
    h.session
        .edit_checklist(
            ChecklistEdit::SetStatus {
                id: 3,
                status: ChecklistStatus::Blocked,
                evidence: None,
                blocker: Some("no base".into()),
            },
            4,
        )
        .unwrap();
    let snap = h.session.snapshot();
    let mut value = serde_json::to_value(&snap).unwrap();
    let round: SessionSnapshot = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(round.checklist.revision, 5);
    value.as_object_mut().unwrap().remove("checklist");
    let legacy: SessionSnapshot = serde_json::from_value(value).unwrap();
    assert!(legacy.checklist.is_empty());

    let dir = h.dir.path().to_path_buf();
    h.rt.block_on(h.session.shutdown());
    let provider = ScriptedProvider::new(vec![done("back").build()]);
    let mut config = HostConfig::new(&dir, ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    let scripted = provider.clone();
    config.providers = std::sync::Arc::new(move |_| Ok(scripted.clone()));
    let (session, mut events) =
        h.rt.block_on(Session::resume(config, h.rt.handle().clone(), round, None))
            .unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match events.try_recv() {
            Ok(SessionEvent::Resumed { .. }) => break,
            Ok(_) => {}
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "resume event missing");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryRecvError::Disconnected) => panic!("resume stream closed"),
        }
    }
    let view = session.checklist();
    assert_eq!(view.revision, 5);
    assert_eq!(
        view.items.iter().map(|item| item.id.0).collect::<Vec<_>>(),
        vec![3, 1, 2]
    );
    assert_eq!(view.items[0].status, ChecklistStatus::Blocked);
    assert_eq!(view.items[0].blocker.as_deref(), Some("no base"));
    let added = session
        .edit_checklist(ChecklistEdit::Add { title: "after".into() }, 5)
        .unwrap();
    assert_eq!(added, 6);
    assert_eq!(session.checklist().items.last().unwrap().id.0, 4);

    let mut live = Harness {
        rt: h.rt,
        session,
        events,
        provider,
        dir: h.dir,
    };
    live.session.prompt("what changed").unwrap();
    live.finish();
    let requests = live.provider.requests();
    let notes = system_notes(&requests[0].messages);
    assert!(
        notes.iter().any(|note| note.contains("3! gamma row: no base")),
        "{notes:?}"
    );
    live.rt.block_on(live.session.shutdown());
}

#[test]
fn plan_mode_allows_the_plan_tool() {
    let mut h = harness(vec![plan("p1", r#"{"add":["draft the api"]}"#), done("drafted")]);
    h.session.set_mode(Mode::Plan).unwrap();
    h.session.prompt("plan only").unwrap();
    let events = h.finish();
    let (_, text, is_error) = plan_result(&events).unwrap();
    assert!(!is_error, "{text}");
    assert_eq!(text, "plan: 1·");
    assert!(!text.contains("Plan mode"));
    assert_eq!(checklist_at(&events).unwrap().2, vec!["draft the api".to_owned()]);
    h.rt.block_on(h.session.shutdown());
}
