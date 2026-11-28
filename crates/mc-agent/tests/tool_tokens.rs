//! Per-tool token visibility on `AgentEvent::ToolResult` (PLAN.md §12.5).

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use mc_agent::{AgentEvent, EXPENSIVE_RESULT_TOKENS, TokenCount, ToolTokens, canonical_string, testing::Script};
use mc_llm::StopReason;
use mc_tokens::{TiktokenEncoding, TiktokenTokenizer, Tokenizer};
use serde_json::json;

fn scripts() -> Vec<Script> {
    vec![
        Script::new()
            .call("c1", "read", r#"{"p":"alpha"}"#)
            .stop(StopReason::ToolUse),
        Script::new().text("done").stop(StopReason::EndTurn),
    ]
}

fn result_tokens(events: &[AgentEvent]) -> ToolTokens {
    events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ToolResult { tokens, .. } => *tokens,
            _ => None,
        })
        .expect("a tool result carries token counts")
}

#[tokio::test]
async fn known_tokenizer_counts_call_and_result() {
    let tokenizer: Arc<dyn Tokenizer> = Arc::new(TiktokenTokenizer::new(TiktokenEncoding::O200kBase).unwrap());
    let expected_call = tokenizer.count(&canonical_string(&json!({"p":"alpha"})));
    let expected_result = tokenizer.count("ok:alpha");
    let tok = Arc::clone(&tokenizer);
    let mut r = rig(
        scripts(),
        vec![echo_read("read", Arc::new(Mutex::new(0)))],
        move |cfg| {
            cfg.tokenizer = Some(Arc::clone(&tok));
        },
    );

    let (_, events) = run(&mut r.agent, "go").await;
    let tokens = result_tokens(&events);
    assert_eq!(tokens.call, TokenCount::known(expected_call));
    assert_eq!(tokens.result, TokenCount::known(expected_result));
    assert!(tokens.call.is_known() && tokens.result.is_known());
    // The hint never changes the text sent to the model.
    let text = events.iter().find_map(|event| match event {
        AgentEvent::ToolResult { text, .. } => Some(text.clone()),
        _ => None,
    });
    assert_eq!(text.as_deref(), Some("ok:alpha"));
}

#[tokio::test]
async fn unknown_tokenizer_reports_unknown_counts() {
    let mut r = rig(scripts(), vec![echo_read("read", Arc::new(Mutex::new(0)))], |cfg| {
        cfg.tokenizer = None;
    });
    let (_, events) = run(&mut r.agent, "go").await;
    assert_eq!(
        result_tokens(&events),
        ToolTokens::new(TokenCount::Unknown, TokenCount::Unknown)
    );
}

#[tokio::test]
async fn ledger_totals_match_the_emitted_counts() {
    let tokenizer: Arc<dyn Tokenizer> = Arc::new(TiktokenTokenizer::new(TiktokenEncoding::O200kBase).unwrap());
    let expected_call = tokenizer.count(&canonical_string(&json!({"p":"alpha"}))) as u64;
    let expected_result = tokenizer.count("ok:alpha") as u64;
    let tok = Arc::clone(&tokenizer);
    let mut r = rig(
        scripts(),
        vec![echo_read("read", Arc::new(Mutex::new(0)))],
        move |cfg| {
            cfg.tokenizer = Some(Arc::clone(&tok));
        },
    );

    let (_, _) = run(&mut r.agent, "go").await;
    let index = r.ledger.index();
    let read = index.tools.get("read").expect("per-tool ledger row");
    assert_eq!(read.calls, 1);
    assert_eq!(read.ok_calls, 1);
    assert_eq!(read.arg_tokens, expected_call);
    assert_eq!(read.result_tokens, expected_result);
}

#[tokio::test]
async fn ledger_keeps_estimates_when_the_event_says_unknown() {
    let mut r = rig(scripts(), vec![echo_read("read", Arc::new(Mutex::new(0)))], |cfg| {
        cfg.tokenizer = None;
    });
    let (_, events) = run(&mut r.agent, "go").await;
    assert_eq!(result_tokens(&events).call, TokenCount::Unknown);
    let read = r.ledger.index().tools.get("read").expect("ledger row").clone();
    // bytes / 4 estimate: {"p":"alpha"} is 13 bytes -> 4 tokens.
    assert_eq!(read.arg_tokens, 4);
    assert_eq!(read.result_tokens, 2);
}

#[test]
fn expensive_hint_is_a_display_flag_only() {
    let expensive = ToolTokens::new(TokenCount::Known(1), TokenCount::Known(EXPENSIVE_RESULT_TOKENS + 1));
    assert!(expensive.is_expensive());
    assert!(!ToolTokens::new(TokenCount::Unknown, TokenCount::Unknown).is_expensive());
    assert!(!ToolTokens::new(TokenCount::Known(1), TokenCount::Known(EXPENSIVE_RESULT_TOKENS)).is_expensive());
}
