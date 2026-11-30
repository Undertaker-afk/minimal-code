//! A saved chat can be displayed without resuming it (frontend request 4).

use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_agent::testing::{Script, ScriptedProvider};
use mc_runtime::fixtures::{
    BUILD_TURN_PROMPT, EDIT_CALL, READ_CALL, RUN_CALL, RUN_COMMAND, TURN_DONE, TURN_EDIT, TURN_READ, TURN_RUN,
    build_turn,
};
use mc_runtime::{
    AssistantBlock, CallRecord, CallResult, ChatView, DisplayRow, Entry, FinishReason, HostConfig,
    INTERRUPTED_BY_RESTART, MemorySnapshotStore, Mode, ModelRegistry, QueuedPrompt, RunRecord, RunState,
    SNAPSHOT_VERSION, Session, SessionEvent, SessionOptions, SessionSnapshot, SessionSnapshotStore, StopReason,
    ToolRowState, TranscriptRecord, Usage, UserKind, apply, apply_all,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

/// What the live reduction and the rebuilt view must agree on.
#[derive(Debug, PartialEq)]
enum Shown {
    User(String, UserKind),
    Assistant(String),
    Tool {
        call_id: String,
        name: String,
        state: ToolRowState,
        arguments: Value,
        output: String,
        is_error: bool,
    },
}

fn shown(view: &ChatView) -> Vec<Shown> {
    view.rows
        .iter()
        .filter_map(|row| match row {
            DisplayRow::User { text, kind } => Some(Shown::User(text.clone(), *kind)),
            DisplayRow::Assistant { text, .. } => Some(Shown::Assistant(text.clone())),
            DisplayRow::Tool(tool) => Some(Shown::Tool {
                call_id: tool.call_id.clone(),
                name: tool.name.clone(),
                state: tool.state,
                arguments: serde_json::from_str(&tool.arguments).expect("tool arguments are JSON"),
                output: tool.output.clone(),
                is_error: tool.is_error,
            }),
            _ => None,
        })
        .collect()
}

fn record(seq: u64, turn: u32, entry: Entry) -> TranscriptRecord {
    TranscriptRecord {
        seq,
        run: 1,
        turn,
        entry,
    }
}

fn call(id: &str, name: &str, args: Value) -> AssistantBlock {
    AssistantBlock::Call(CallRecord {
        id: id.into(),
        name: name.into(),
        args,
    })
}

fn results(id: &str, text: &str) -> Entry {
    Entry::ToolResults {
        results: vec![CallResult {
            id: id.into(),
            text: text.into(),
            is_error: false,
        }],
        notes: Vec::new(),
    }
}

fn snapshot(runs: Vec<RunRecord>, transcript: Vec<TranscriptRecord>) -> SessionSnapshot {
    SessionSnapshot {
        version: SNAPSHOT_VERSION,
        session_id: "chat-1".into(),
        revision: 1,
        workspace: std::env::temp_dir(),
        model: "mock-a".into(),
        mode: Mode::Plan,
        turns: 4,
        usage: Usage::default(),
        usd: 0.5,
        last_run: runs.last().map_or(0, |run| run.run),
        runs,
        transcript,
        queue: vec![QueuedPrompt {
            id: 1,
            text: "later".into(),
            inputs: Vec::new(),
        }],
        queue_held: true,
        next_queue_id: 1,
        last_finish: None,
        checklist: Default::default(),
        changes: Vec::new(),
        pending_prompts: Vec::new(),
        goal: None,
        tasks: Vec::new(),
    }
}

fn build_turn_snapshot() -> SessionSnapshot {
    let run = RunRecord {
        run: 1,
        prompt: BUILD_TURN_PROMPT.into(),
        state: RunState::Finished,
        detail: None,
        finish: Some(FinishReason::Done),
    };
    let transcript = vec![
        record(0, 1, Entry::User(BUILD_TURN_PROMPT.into())),
        record(
            1,
            1,
            Entry::Assistant(vec![
                AssistantBlock::Text(TURN_READ.into()),
                call(READ_CALL, "read", json!({"path": "note.txt"})),
            ]),
        ),
        record(2, 2, results(READ_CALL, "read ok")),
        record(
            3,
            2,
            Entry::Assistant(vec![
                AssistantBlock::Text(TURN_RUN.into()),
                call(RUN_CALL, "run", json!({"cmd": RUN_COMMAND})),
            ]),
        ),
        record(4, 3, results(RUN_CALL, "exit 0\nfixture-ok")),
        record(
            5,
            3,
            Entry::Assistant(vec![
                AssistantBlock::Text(TURN_EDIT.into()),
                call(
                    EDIT_CALL,
                    "edit",
                    json!({"input": "[note.txt#0000]\nPUT 1.=1:\n+beta\n"}),
                ),
            ]),
        ),
        record(6, 4, results(EDIT_CALL, "edit ok")),
        record(7, 4, Entry::Assistant(vec![AssistantBlock::Text(TURN_DONE.into())])),
    ];
    snapshot(vec![run], transcript)
}

#[test]
fn rebuilt_view_matches_the_live_reduced_fixture() {
    let mut live = ChatView::new("mock-a");
    live.push_prompt(BUILD_TURN_PROMPT);
    apply_all(&mut live, &build_turn());

    let stored = build_turn_snapshot();
    stored.validate().expect("valid snapshot");
    let rebuilt = ChatView::from_snapshot(&stored);

    assert_eq!(shown(&rebuilt), shown(&live));
    assert_eq!(
        shown(&rebuilt).len(),
        1 + 4 + 3,
        "prompt, four assistant bubbles, three tool rows"
    );
    assert!(rebuilt.rows.iter().any(|row| matches!(
        row,
        DisplayRow::Outcome {
            reason: FinishReason::Done,
            ..
        }
    )));
    assert_eq!(
        (rebuilt.model.as_str(), rebuilt.mode, rebuilt.turns, rebuilt.usd),
        ("mock-a", Mode::Plan, 4, 0.5)
    );
    assert_eq!(rebuilt.queue.len(), 1);
    assert!(rebuilt.queue_held);
    assert_eq!(rebuilt.run_state, Some(RunState::Finished));
    assert!(rebuilt.active_run.is_none() && rebuilt.approvals.is_empty() && rebuilt.questions.is_empty());
}

#[test]
fn an_interrupted_trailing_run_shows_as_failed() {
    let runs = vec![
        RunRecord {
            run: 1,
            prompt: "one".into(),
            state: RunState::Finished,
            detail: None,
            finish: Some(FinishReason::Done),
        },
        RunRecord {
            run: 2,
            prompt: "two".into(),
            state: RunState::Running,
            detail: None,
            finish: None,
        },
    ];
    let transcript = vec![
        record(0, 1, Entry::User("one".into())),
        record(1, 1, Entry::Assistant(vec![AssistantBlock::Text("hi".into())])),
    ];
    let view = ChatView::from_snapshot(&snapshot(runs, transcript));
    assert_eq!(view.run_state, Some(RunState::Failed));
    assert!(view.rows.iter().any(|row| matches!(
        row,
        DisplayRow::Notice { run: 2, text } if text == INTERRUPTED_BY_RESTART
    )));
}

#[test]
fn steer_entries_failed_details_and_empty_snapshots_are_handled() {
    let transcript = vec![
        record(0, 1, Entry::User("first".into())),
        record(
            1,
            1,
            Entry::Assistant(vec![AssistantBlock::Text("a".into()), AssistantBlock::Text("b".into())]),
        ),
        record(2, 2, Entry::User("steer".into())),
        record(3, 2, Entry::System("note".into())),
    ];
    let runs = vec![RunRecord {
        run: 1,
        prompt: "first".into(),
        state: RunState::Failed,
        detail: Some("provider error".into()),
        finish: None,
    }];
    let view = ChatView::from_snapshot(&snapshot(runs, transcript));
    assert_eq!(
        shown(&view),
        vec![
            Shown::User("first".into(), UserKind::Prompt),
            Shown::Assistant("ab".into()),
            Shown::User("steer".into(), UserKind::Steer),
        ]
    );
    assert!(
        view.rows
            .iter()
            .any(|row| matches!(row, DisplayRow::Notice { text, .. } if text == "provider error"))
    );
    assert!(
        ChatView::from_snapshot(&snapshot(Vec::new(), Vec::new()))
            .rows
            .is_empty()
    );
}

#[test]
fn a_real_session_snapshot_rebuilds_to_the_live_view() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("one.txt"), "first file text\n").unwrap();
    let provider = ScriptedProvider::new(vec![
        Script::new()
            .text("Reading.")
            .call("c1", "read", r#"{"path":"one.txt"}"#)
            .stop(StopReason::ToolUse)
            .build(),
        Script::new().text("All done.").stop(StopReason::EndTurn).build(),
    ]);
    let mut config = HostConfig::new(
        dir.path(),
        ModelRegistry::from_toml_str("[models.mock-a]\nprovider = \"prov-a\"\n").unwrap(),
        "mock-a",
    );
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    let store = Arc::new(MemorySnapshotStore::new());
    let options = SessionOptions {
        id: Some("chat-live".into()),
        store: Some(store.clone()),
        title_generator: None,
    };
    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt
        .block_on(Session::open_with(config, rt.handle().clone(), options))
        .unwrap();
    let mut live = ChatView::new("mock-a");
    session.prompt("read it").unwrap();
    live.push_prompt("read it");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut finished = false;
    while !finished {
        assert!(Instant::now() < deadline, "timed out");
        for event in events.drain() {
            finished |= matches!(
                event,
                SessionEvent::RunState {
                    state: RunState::Finished,
                    ..
                }
            );
            apply(&mut live, &event);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    rt.block_on(session.shutdown());
    let saved = store.load_snapshot("chat-live").unwrap().expect("saved");
    let rebuilt = ChatView::from_snapshot(&saved);
    assert_eq!(shown(&rebuilt), shown(&live));
}
