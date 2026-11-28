mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use mc_agent::{FinishReason, ToolResult, testing::Script};
use mc_llm::StopReason;
use tokio::{sync::Barrier, time::timeout};

type Log = Arc<Mutex<Vec<String>>>;

fn log() -> Log {
    Arc::new(Mutex::new(Vec::new()))
}

fn pos(log: &Log, entry: &str) -> usize {
    log.lock()
        .unwrap()
        .iter()
        .position(|e| e == entry)
        .unwrap_or_else(|| panic!("{entry} not in {:?}", log.lock().unwrap()))
}

/// A tool that logs `start:<tag>` / `end:<tag>` around a short sleep; `tag` comes from `args.tag`.
fn logged(name: &'static str, kind: Kind, log: &Log) -> Arc<dyn mc_agent::Tool> {
    let log = Arc::clone(log);
    tool(name, kind, move |args, _| {
        let log = Arc::clone(&log);
        fut(async move {
            let tag = args["tag"].as_str().unwrap_or("?").to_owned();
            log.lock().unwrap().push(format!("start:{tag}"));
            tokio::time::sleep(Duration::from_millis(60)).await;
            log.lock().unwrap().push(format!("end:{tag}"));
            ToolResult::ok(format!("done:{tag}"))
        })
    })
}

#[tokio::test]
async fn read_only_calls_run_concurrently() {
    // Both reads wait on a 2-party barrier: only concurrent execution gets past it.
    let barrier = Arc::new(Barrier::new(2));
    let t = tool("read", Kind::Read, move |args, _| {
        let barrier = Arc::clone(&barrier);
        fut(async move {
            match timeout(Duration::from_secs(5), barrier.wait()).await {
                Ok(_) => ToolResult::ok(format!("met:{}", args["p"])),
                Err(_) => ToolResult::error("serialized"),
            }
        })
    });
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "read", r#"{"p":1}"#)
                .call("b", "read", r#"{"p":2}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![t],
        |_| {},
    );
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(result_texts(&r.provider.requests()[1].messages, 2), ["met:1", "met:2"]);
}

#[tokio::test]
async fn writes_serialize_per_path_and_reads_wait_for_earlier_writes() {
    let log = log();
    let mut r = rig(
        vec![
            Script::new()
                .call("w1", "edit", r#"{"path":"a","tag":"a1"}"#)
                .call("w2", "edit", r#"{"path":"a","tag":"a2"}"#)
                .call("w3", "edit", r#"{"path":"b","tag":"b1"}"#)
                .call("r1", "read", r#"{"tag":"r"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![logged("edit", Kind::Write, &log), logged("read", Kind::Read, &log)],
        |_| {},
    );
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    // Same path: strictly in message order.
    assert!(pos(&log, "end:a1") < pos(&log, "start:a2"));
    // Different path: overlaps the first write.
    assert!(pos(&log, "start:b1") < pos(&log, "end:a1"));
    // A read issued after writes waits for every one of them.
    let read_start = pos(&log, "start:r");
    for tag in ["end:a1", "end:a2", "end:b1"] {
        assert!(pos(&log, tag) < read_start, "{tag} must precede the read");
    }
    // Results keep message order regardless of completion order.
    assert_eq!(
        result_texts(&r.provider.requests()[1].messages, 2),
        ["done:a1", "done:a2", "done:b1", "done:r"]
    );
}

#[tokio::test]
async fn reads_before_a_write_finish_first() {
    let log = log();
    let mut r = rig(
        vec![
            Script::new()
                .call("r1", "read", r#"{"tag":"r"}"#)
                .call("w1", "edit", r#"{"path":"a","tag":"w"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![logged("edit", Kind::Write, &log), logged("read", Kind::Read, &log)],
        |_| {},
    );
    run(&mut r.agent, "go").await;
    assert!(pos(&log, "end:r") < pos(&log, "start:w"));
}

#[tokio::test]
async fn exclusive_calls_run_alone_in_message_order() {
    let log = log();
    let mut r = rig(
        vec![
            Script::new()
                .call("r1", "read", r#"{"tag":"r1"}"#)
                .call("x", "run", r#"{"tag":"x"}"#)
                .call("r2", "read", r#"{"tag":"r2"}"#)
                .call("w", "edit", r#"{"path":"p","tag":"w"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![
            logged("edit", Kind::Write, &log),
            logged("read", Kind::Read, &log),
            logged("run", Kind::Global, &log),
        ],
        |_| {},
    );
    run(&mut r.agent, "go").await;
    assert!(pos(&log, "end:r1") < pos(&log, "start:x"));
    assert!(pos(&log, "end:x") < pos(&log, "start:r2"));
    assert!(pos(&log, "end:x") < pos(&log, "start:w"));
}

#[tokio::test]
async fn a_tool_that_declares_nothing_is_exclusive() {
    let log = log();
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "plain", r#"{"tag":"p1"}"#)
                .call("b", "read", r#"{"tag":"r"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![logged("plain", Kind::Plain, &log), logged("read", Kind::Read, &log)],
        |_| {},
    );
    run(&mut r.agent, "go").await;
    assert!(pos(&log, "end:p1") < pos(&log, "start:r"));
}
