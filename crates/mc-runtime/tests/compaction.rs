//! End-to-end compaction tests through `mc-runtime` (`AgentHost`, `Workspace`, `Session`, `SqliteChatStore`).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent, CompactionOutcome, Entry, FinishReason,
    testing::{Script, ScriptedProvider},
};
use mc_core::PathKey;
use mc_llm::StopReason;
use mc_runtime::{
    AgentHost, HostConfig, Session, SessionEvent, SessionSnapshotStore, SqliteChatStore, UserInput, Workspace,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock]\nprovider = \"prov\"\ncontext = 2000\n";

fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    Runtime::new().unwrap().block_on(fut)
}

fn find_tag(text: &str, path: &str) -> String {
    let prefix = format!("[{path}#");
    let start = text
        .find(&prefix)
        .unwrap_or_else(|| panic!("missing `{prefix}` in `{text}`"))
        + prefix.len();
    text[start..start + 4].to_owned()
}

#[test]
fn compacting_past_read_forces_edit_to_request_fresh_evidence() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "line1\nline2\nline3\n").unwrap();

    // Turn 1: read a.txt -> text
    // Turn 2: attempt edit with pre-compaction tag (expect Error[unseen]) -> retry edit (now revealed) -> done!
    let provider = ScriptedProvider::new(vec![
        Script::new()
            .call("c1", "read", r#"{"path":"a.txt"}"#)
            .stop(StopReason::ToolUse)
            .build(),
        Script::new().text("read a.txt").stop(StopReason::EndTurn).build(),
        Script::new().text("ready").stop(StopReason::EndTurn).build(),
    ]);

    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    let p_clone = provider.clone();
    config.providers = Arc::new(move |_| Ok(p_clone.clone()));
    let host = AgentHost::new(config).unwrap();
    let mut agent = host.build_agent().unwrap();

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    block_on(agent.run("read a.txt", &tx));
    block_on(agent.run("prepare next step", &tx));

    // Extract the tag observed during the first read from the transcript.
    let read_result_text = agent
        .transcript()
        .entries()
        .iter()
        .find_map(|e| match e {
            Entry::ToolResults { results, .. } => results.first().map(|r| r.text.clone()),
            _ => None,
        })
        .unwrap();
    let tag = find_tag(&read_result_text, "a.txt");

    // Compact past the read [0..to).
    let outcome = agent.compact_now();
    assert!(
        matches!(
            outcome,
            CompactionOutcome::Compacted {
                from: 0,
                to,
                forgotten_evidence: 1
            } if to >= 4
        ),
        "{outcome:?}"
    );

    // Now have the model attempt an edit using the forgotten pre-compaction tag.
    let patch = format!("[a.txt#{tag}]\nPUT 2.=2:\n+line2-edited\n");
    let next_provider = ScriptedProvider::new(vec![
        Script::new()
            .call("e1", "edit", &serde_json::json!({"input": patch}).to_string())
            .stop(StopReason::ToolUse)
            .build(),
        Script::new()
            .call("e2", "edit", &serde_json::json!({"input": patch}).to_string())
            .stop(StopReason::ToolUse)
            .build(),
        Script::new().text("edited").stop(StopReason::EndTurn).build(),
    ]);
    let mut next_cfg = agent.config().clone();
    next_cfg.model = "mock".into();
    agent.switch_model(next_provider.clone(), next_cfg).unwrap();

    let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
    let summary = block_on(agent.run("apply edit", &tx2));
    assert_eq!(summary.reason, FinishReason::Done);

    let mut tool_results = Vec::new();
    while let Ok(ev) = rx2.try_recv() {
        if let AgentEvent::ToolResult { id, text, is_error, .. } = ev {
            tool_results.push((id, is_error, text));
        }
    }
    assert_eq!(tool_results[0].0, "e1");
    assert!(
        tool_results[0].1,
        "first edit after compaction must fail: {:?}",
        tool_results[0]
    );
    assert!(
        tool_results[0].2.contains("Error[unseen]"),
        "expected Error[unseen] reveal, got: {}",
        tool_results[0].2
    );
    assert_eq!(tool_results[1].0, "e2");
    assert!(
        !tool_results[1].1,
        "edit after reveal should succeed: {:?}",
        tool_results[1]
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "line1\nline2-edited\nline3\n"
    );
}

#[test]
fn compacting_past_read_blocks_write_overwrite_until_reread() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.txt"), "old\n").unwrap();

    let provider = ScriptedProvider::new(vec![
        Script::new()
            .call("c1", "read", r#"{"path":"b.txt"}"#)
            .stop(StopReason::ToolUse)
            .build(),
        Script::new().text("read b").stop(StopReason::EndTurn).build(),
        Script::new().text("ok").stop(StopReason::EndTurn).build(),
        Script::new()
            .call("w1", "write", r#"{"path":"b.txt","content":"new\n"}"#)
            .stop(StopReason::ToolUse)
            .build(),
        Script::new().text("blocked").stop(StopReason::EndTurn).build(),
    ]);

    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    let p_clone = provider.clone();
    config.providers = Arc::new(move |_| Ok(p_clone.clone()));
    let host = AgentHost::new(config).unwrap();
    let mut agent = host.build_agent().unwrap();

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    block_on(agent.run("read b", &tx));
    block_on(agent.run("prepare", &tx));
    assert!(matches!(agent.compact_now(), CompactionOutcome::Compacted { .. }));

    let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
    block_on(agent.run("overwrite b", &tx2));
    let mut denied = false;
    while let Ok(ev) = rx2.try_recv() {
        if let AgentEvent::ToolResult { id, is_error, text, .. } = ev
            && id == "w1"
        {
            assert!(is_error);
            assert!(text.contains("Error[unread]"), "{text}");
            denied = true;
        }
    }
    assert!(denied);
    assert_eq!(std::fs::read_to_string(dir.path().join("b.txt")).unwrap(), "old\n");
}

#[test]
fn workspace_seen_invalidator_restores_only_still_live_ranges() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("c.txt"), "1\n2\n3\n4\n5\n6\n").unwrap();
    let ws = Workspace::open(dir.path(), vec![]).unwrap();
    let invalidator = ws.seen_invalidator();

    let read_tool = ws.tool("read").unwrap();
    let first = block_on(read_tool.execute(
        serde_json::json!({"path": "c.txt:1-3"}),
        mc_agent::ToolCtx::detached("r1"),
    ));
    let second = block_on(read_tool.execute(
        serde_json::json!({"path": "c.txt:5-6"}),
        mc_agent::ToolCtx::detached("r2"),
    ));
    assert_eq!(first.evidence.len(), 1);
    assert_eq!(second.evidence.len(), 1);

    let outcome = invalidator.invalidate_compacted(&first.evidence, &second.evidence, &[]);
    assert_eq!(outcome, mc_agent::InvalidationOutcome::Enforced);

    let ctx = ws.tool("read").unwrap();
    let _ = ctx;
    // Verify through edit: line 2 (from compacted r1) is unseen, while line 5 (from still-live r2) is seen.
    let edit_tool = ws.tool("edit").unwrap();
    let tag_hex = first.evidence[0].format_tag();
    let bad = block_on(edit_tool.execute(
        serde_json::json!({"input": format!("[c.txt#{tag_hex}]\nPUT 2.=2:\n+two\n")}),
        mc_agent::ToolCtx::detached("e1"),
    ));
    assert!(bad.is_error && bad.text.contains("Error[unseen]"), "{}", bad.text);

    let ok = block_on(edit_tool.execute(
        serde_json::json!({"input": format!("[c.txt#{tag_hex}]\nPUT 5.=5:\n+five\n")}),
        mc_agent::ToolCtx::detached("e2"),
    ));
    assert!(!ok.is_error, "{}", ok.text);
    let _ = PathKey("c.txt".into());
}

#[test]
fn compacted_transcript_persists_in_chat_store_and_reopens_for_resume() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "hello\nworld\n").unwrap();

    // Craft enough usage on turn 1/2 to trigger automatic compaction at 80% of context=1000 on turn 3.
    let provider = ScriptedProvider::new(vec![
        Script::new()
            .call("c1", "read", r#"{"path":"a.txt"}"#)
            .usage(420, 20)
            .stop(StopReason::ToolUse)
            .build(),
        Script::new()
            .text("read done")
            .usage(450, 20)
            .stop(StopReason::EndTurn)
            .build(),
        Script::new()
            .text("second turn")
            .usage(1700, 20)
            .stop(StopReason::EndTurn)
            .build(),
        Script::new()
            .text("third turn after compaction")
            .usage(200, 10)
            .stop(StopReason::EndTurn)
            .build(),
        Script::new()
            .text("after reopen")
            .usage(200, 10)
            .stop(StopReason::EndTurn)
            .build(),
    ]);

    let db_path = dir.path().join("chats.db");
    let chat_store = Arc::new(SqliteChatStore::open(&db_path).unwrap());

    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    let p_clone = provider.clone();
    config.providers = Arc::new(move |_| Ok(p_clone.clone()));

    let rt = Runtime::new().unwrap();
    let (session, mut events) = rt
        .block_on(Session::open_with(
            config.clone(),
            rt.handle().clone(),
            mc_runtime::SessionOptions {
                store: Some(chat_store.clone()),
                ..Default::default()
            },
        ))
        .unwrap();

    let wait_done = |events: &mut mc_runtime::SessionEvents| {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut saw_compaction = false;
        loop {
            match events.try_recv() {
                Ok(SessionEvent::Agent {
                    event: AgentEvent::Guard { kind, .. },
                    ..
                }) if kind == "compaction" => {
                    saw_compaction = true;
                }
                Ok(SessionEvent::Agent {
                    event: AgentEvent::Finished(_),
                    ..
                }) => return saw_compaction,
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryRecvError::Disconnected) => panic!("closed"),
            }
        }
    };

    session.submit(vec![UserInput::Text("first prompt".into())]).unwrap();
    assert!(!wait_done(&mut events));

    session.submit(vec![UserInput::Text("second prompt".into())]).unwrap();
    assert!(!wait_done(&mut events));

    session
        .submit(vec![UserInput::Text("third prompt triggers auto compaction".into())])
        .unwrap();
    assert!(wait_done(&mut events), "expected automatic compaction at 80% context");

    let session_id = session.info().session_id;
    rt.block_on(session.shutdown());

    // Reload snapshot from SQLite and verify Entry::Compaction persisted.
    let loaded = chat_store.load_snapshot(&session_id).unwrap().unwrap();
    assert!(
        loaded
            .transcript
            .iter()
            .any(|r| matches!(r.entry, Entry::Compaction(_))),
        "expected Entry::Compaction in persisted transcript"
    );

    // Reopen session from SQLite store and submit a post-resume turn.
    let (resumed, mut resumed_events) = rt
        .block_on(Session::resume_from_store(
            config,
            rt.handle().clone(),
            chat_store,
            &session_id,
        ))
        .unwrap();
    resumed
        .submit(vec![UserInput::Text("fourth prompt after reopen".into())])
        .unwrap();
    let _ = wait_done(&mut resumed_events);
    rt.block_on(resumed.shutdown());

    let reqs = provider.requests();
    let last_msgs = format!("{:?}", reqs.last().unwrap().messages);
    assert!(last_msgs.contains("[COMPACTION SUMMARY"), "{last_msgs}");
    assert!(last_msgs.contains("fourth prompt after reopen"), "{last_msgs}");
}
