mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use mc_agent::{AgentEvent, Entry, FinishReason, ResultOrigin, ToolResult, testing::Script};
use mc_llm::StopReason;
use mc_tokens::LedgerEvent;
use serde_json::json;
use tokio::time::timeout;

fn count() -> Arc<Mutex<u32>> {
    Arc::new(Mutex::new(0))
}

fn guard_rows(r: &Rig, kind: &str) -> Vec<(Option<u32>, Option<u32>)> {
    r.ledger
        .events()
        .iter()
        .filter_map(|e| match e {
            LedgerEvent::Guard(g) if g.kind == kind => Some((g.dropped, g.saved_tok_est)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn identical_calls_in_one_message_run_once() {
    let n = count();
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "read", r#"{"p":"x","q":1}"#)
                .call("b", "read", r#"{"q":1,"p":"x"}"#)
                .call("c", "read", r#"{"p":"x","q":1}"#)
                .call("d", "read", r#"{"p":"other"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", n.clone())],
        |_| {},
    );
    let (_, events) = run(&mut r.agent, "go").await;
    assert_eq!(*n.lock().unwrap(), 2);
    assert_eq!(
        result_texts(&r.provider.requests()[1].messages, 2),
        [
            "ok:x",
            "duplicate of call #1; skipped",
            "duplicate of call #1; skipped",
            "ok:other"
        ]
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::ToolResult { id, origin: ResultOrigin::Guard, is_error: false, .. } if id == "b"
    )));
    let rows = guard_rows(&r, "duplicate_calls");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, Some(2));
    assert!(rows[0].1.unwrap() > 0);
}

#[tokio::test]
async fn more_than_three_duplicates_aggregate() {
    let n = count();
    let mut script = Script::new();
    for i in 0..6 {
        script = script.call(&format!("c{i}"), "read", r#"{"p":"x"}"#);
    }
    let mut r = rig(
        vec![
            script.stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", n.clone())],
        |_| {},
    );
    run(&mut r.agent, "go").await;
    assert_eq!(*n.lock().unwrap(), 1);
    let texts = result_texts(&r.provider.requests()[1].messages, 2);
    assert_eq!(texts[0], "ok:x");
    assert_eq!(
        texts[1],
        "duplicate of call #1; skipped (5 identical calls in this message)"
    );
    assert_eq!(texts[5], "skipped (see #1)");
}

#[tokio::test]
async fn calls_beyond_24_per_message_are_skipped() {
    let n = count();
    let mut script = Script::new();
    for i in 0..30 {
        script = script.call(&format!("c{i}"), "read", &format!(r#"{{"p":"{i}"}}"#));
    }
    let mut r = rig(
        vec![
            script.stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", n.clone())],
        |_| {},
    );
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(*n.lock().unwrap(), 24);
    let texts = result_texts(&r.provider.requests()[1].messages, 2);
    assert_eq!(texts.len(), 30, "every call still gets a result");
    assert_eq!(texts[23], "ok:23");
    assert_eq!(texts[24], "skipped: too many calls (max 24 per message; 6 not run)");
    assert_eq!(texts[29], "skipped: too many calls");
    assert_eq!(guard_rows(&r, "too_many_calls")[0].0, Some(6));
    r.agent.transcript().check_valid().unwrap();
}

#[tokio::test]
async fn the_cap_is_configurable() {
    let n = count();
    let mut script = Script::new();
    for i in 0..4 {
        script = script.call(&format!("c{i}"), "read", &format!(r#"{{"p":"{i}"}}"#));
    }
    let mut r = rig(
        vec![
            script.stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", n.clone())],
        |c| c.max_calls_per_message = 2,
    );
    run(&mut r.agent, "go").await;
    assert_eq!(*n.lock().unwrap(), 2);
}

fn failing_edit(runs: Arc<Mutex<u32>>) -> Arc<dyn mc_agent::Tool> {
    tool("edit", Kind::Plain, move |_, _| {
        let runs = Arc::clone(&runs);
        fut(async move {
            *runs.lock().unwrap() += 1;
            ToolResult::error("stale: tag changed")
        })
    })
}

#[tokio::test]
async fn same_failing_call_gets_a_hint_at_3_and_pauses_at_5() {
    let runs = count();
    let scripts = (0..8)
        .map(|i| {
            Script::new()
                .call(&format!("c{i}"), "edit", r#"{"x":1}"#)
                .stop(StopReason::ToolUse)
        })
        .collect();
    let mut r = rig(scripts, vec![failing_edit(runs.clone())], |_| {});
    let (summary, events) = run(&mut r.agent, "go").await;
    assert!(
        matches!(&summary.reason, FinishReason::NeedsUser(m) if m.contains("edit")),
        "{:?}",
        summary.reason
    );
    assert_eq!(summary.turns, 5);
    assert_eq!(*runs.lock().unwrap(), 5);
    assert_eq!(texts(&events, "c0"), ["stale: tag changed"]);
    assert_eq!(texts(&events, "c1"), ["stale: tag changed"]);
    assert_eq!(
        texts(&events, "c2"),
        ["stale: tag changed\nloop: same call failed 3×; change approach (re-read, use a different op)"]
    );
    assert!(texts(&events, "c4")[0].contains("failed 5×"));
    // The paused history is valid, so the session can continue after the user answers.
    r.agent.transcript().check_valid().unwrap();
    assert_eq!(guard_rows(&r, "repeated_failure").len(), 1);
}

#[tokio::test]
async fn a_different_argument_or_a_success_resets_the_streak() {
    let runs = count();
    let mut scripts = Vec::new();
    for i in 0..4 {
        // Alternate arguments: never the same failing call twice in a row... but counts are per call.
        scripts.push(
            Script::new()
                .call(&format!("c{i}"), "edit", &json!({"x": i % 2}).to_string())
                .stop(StopReason::ToolUse),
        );
    }
    scripts.push(Script::new().text("ok").stop(StopReason::EndTurn));
    let mut r = rig(scripts, vec![failing_edit(runs)], |_| {});
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    // Each argument value failed only twice.
    assert!(
        events
            .iter()
            .all(|e| !matches!(e, AgentEvent::ToolResult { text, .. } if text.contains("loop:")))
    );
}

fn runaway_call(id: &str) -> Script {
    let mut s = Script::new().call_start(id, "edit");
    for _ in 0..60 {
        s = s.args_delta(id, "PUT 12.=14: let value = compute(a, b, c);\\n");
    }
    // If the watchdog failed to cancel the stream the test would hang here.
    s.hang()
}

#[tokio::test]
async fn watchdog_cancels_a_runaway_stream_and_retries_with_a_note() {
    let n = count();
    let mut r = rig(
        vec![
            runaway_call("c1"),
            Script::new().text("replanned").usage(5, 5).stop(StopReason::EndTurn),
        ],
        vec![failing_edit(n.clone())],
        |_| {},
    );
    let (summary, events) = timeout(Duration::from_secs(10), run(&mut r.agent, "go")).await.unwrap();
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(*n.lock().unwrap(), 0, "the partial call must never run");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::Guard { kind, .. } if kind == "watchdog"))
    );
    // The aborted response is not in the transcript; a system note is.
    let entries = r.agent.transcript().entries();
    assert!(matches!(entries[0], Entry::User(_)));
    assert!(matches!(&entries[1], Entry::System(s) if s.contains("runaway guard")));
    assert!(matches!(entries[2], Entry::Assistant(_)));
    r.agent.transcript().check_valid().unwrap();
    assert_eq!(guard_rows(&r, "watchdog").len(), 1);
    // The tokens burned before the abort are still charged.
    assert!(summary.usage.output > 0);
}

#[tokio::test]
async fn watchdog_gives_up_after_too_many_runaways() {
    let mut r = rig(
        vec![runaway_call("a"), runaway_call("b"), runaway_call("c")],
        vec![failing_edit(count())],
        |c| c.max_watchdog_retries = 1,
    );
    let (summary, _) = timeout(Duration::from_secs(10), run(&mut r.agent, "go")).await.unwrap();
    assert!(matches!(&summary.reason, FinishReason::Error(m) if m.contains("runaway")));
    assert_eq!(summary.turns, 2);
}

#[tokio::test]
async fn watchdog_can_be_disabled() {
    let mut r = rig(
        vec![
            Script::new()
                .call_start("c", "edit")
                .args_delta("c", &"x".repeat(5000))
                .stop(StopReason::MaxTokens),
        ],
        vec![failing_edit(count())],
        |c| {
            c.watchdog = None;
            c.max_truncation_retries = 0;
        },
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Truncated);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::Guard { kind, .. } if kind == "watchdog"))
    );
}
