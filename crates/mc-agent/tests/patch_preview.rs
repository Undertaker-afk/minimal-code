//! Streaming `edit` previews (PLAN.md §8.6, §12.3). Preview failures never change the tool result.

mod common;

use std::sync::Arc;

use common::*;
use mc_agent::testing::Script;
use mc_agent::{
    AgentEvent, PREVIEW_BYTE_CAP, PatchEvent, ResultOrigin, Tool, ToolResult, ToolTokens, canonical_string,
};
use mc_llm::{Event, StopReason};
use mc_patch::{ParseErrorKind, parse_events};
use serde_json::Value;

fn echo(name: &'static str) -> Arc<dyn Tool> {
    tool(name, Kind::Plain, |args, _| {
        let text = canonical_string(&args);
        fut(async move { ToolResult::ok(text) })
    })
}

fn args_json(patch: &str) -> String {
    serde_json::json!({ "input": patch }).to_string()
}

/// Splits `json` at byte offsets. An offset inside a character stays buffered until the character completes,
/// which is what a provider emits when a socket read tears a UTF-8 sequence.
fn framed_chunks(json: &str, cuts: &[usize]) -> Vec<String> {
    let bytes = json.as_bytes();
    let mut points: Vec<usize> = cuts
        .iter()
        .copied()
        .filter(|cut| (1..bytes.len()).contains(cut))
        .collect();
    points.sort_unstable();
    points.dedup();
    points.push(bytes.len());
    let mut out = Vec::new();
    let mut pending: Vec<u8> = Vec::new();
    let mut prev = 0usize;
    for point in points {
        pending.extend_from_slice(&bytes[prev..point]);
        prev = point;
        let mut end = pending.len();
        while end > 0 && std::str::from_utf8(&pending[..end]).is_err() {
            end -= 1;
        }
        if end > 0 {
            out.push(std::str::from_utf8(&pending[..end]).expect("utf-8 prefix").to_owned());
            pending.drain(..end);
        }
    }
    assert!(pending.is_empty(), "arguments ended inside a utf-8 character");
    out
}

fn split_once(json: &str, at: usize) -> Vec<String> {
    assert!(json.is_char_boundary(at), "caller split is not a char boundary");
    vec![json[..at].to_owned(), json[at..].to_owned()]
}

async fn run_named(name: &'static str, deltas: &[String]) -> Vec<AgentEvent> {
    let mut script = Script::new().call_start("c1", name);
    for delta in deltas {
        script = script.args_delta("c1", delta);
    }
    script = script
        .event(Event::ToolCallEnd {
            id: "c1".into(),
            arguments: Value::Null,
            recovered: false,
        })
        .stop(StopReason::ToolUse);
    let mut rig = rig(
        vec![script, Script::new().text("done").stop(StopReason::EndTurn)],
        vec![echo(name)],
        |cfg| cfg.watchdog = None,
    );
    let (_, events) = run(&mut rig.agent, "go").await;
    events
}

fn previews(events: &[AgentEvent]) -> Vec<PatchEvent> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::PatchPreview { id, event } => {
                assert_eq!(id, "c1");
                Some(event.clone())
            }
            _ => None,
        })
        .collect()
}

/// Tool result with the tool name erased, so an `edit` call can be compared with another tool.
fn result_facts(events: &[AgentEvent]) -> (String, String, bool, ResultOrigin, Option<ToolTokens>) {
    for event in events {
        if let AgentEvent::ToolResult {
            id,
            text,
            is_error,
            origin,
            command,
            tokens,
            ..
        } = event
        {
            assert!(command.is_none());
            return (id.clone(), text.clone(), *is_error, *origin, *tokens);
        }
    }
    panic!("missing tool result");
}

async fn assert_same_result(patch_json: &[String]) {
    let edit = run_named("edit", patch_json).await;
    let read = run_named("read", patch_json).await;
    assert!(
        read.iter()
            .all(|event| !matches!(event, AgentEvent::PatchPreview { .. })),
        "non-edit tools emit no preview"
    );
    assert_eq!(result_facts(&edit), result_facts(&read));
}

#[tokio::test]
async fn chunk_splits_match_the_one_shot_parse() {
    let patch = "[a.py#A1B2]\nPUT 1.=1:\n+café 😀\n[b.rs#00FF]\nPUT 2.=3:\n+two\n";
    let json = args_json(patch);
    let emoji_at = json.find('😀').expect("emoji");
    assert!(emoji_at + 1 < json.len() && !json.is_char_boundary(emoji_at + 1));
    let cafe_at = json.find('é').expect("é");
    assert!(!json.is_char_boundary(cafe_at + 1));

    let mut char_chunks = Vec::new();
    for ch in json.chars() {
        char_chunks.push(ch.to_string());
    }
    for deltas in [
        framed_chunks(&json, &[emoji_at + 1, cafe_at + 1]),
        char_chunks,
        framed_chunks(&json, &[json.len() / 2, json.len() / 3]),
    ] {
        assert_eq!(deltas.concat(), json);
        let events = run_named("edit", &deltas).await;
        assert_eq!(previews(&events), parse_events(patch));
        assert_same_result(&deltas).await;
    }

    let escaped = "{\"input\":\"[a.py#A1B2]\\nPUT 1.=1:\\n+caf\\u00e9\\n\"}";
    let escaped_patch = "[a.py#A1B2]\nPUT 1.=1:\n+café\n";
    assert_eq!(
        serde_json::from_str::<Value>(escaped).unwrap()["input"].as_str(),
        Some(escaped_patch)
    );
    let newline = escaped.find("\\n").expect("newline escape");
    let hex = escaped.find("\\u00e9").expect("hex escape");
    let deltas = {
        let mut cuts = vec![newline + 1, hex + 4];
        cuts.sort_unstable();
        let mut parts = Vec::new();
        let mut last = 0;
        for cut in cuts {
            parts.push(escaped[last..cut].to_owned());
            last = cut;
        }
        parts.push(escaped[last..].to_owned());
        parts
    };
    assert!(
        deltas
            .iter()
            .any(|part| part.ends_with('\\') || part.starts_with('n') || part.starts_with("e9"))
    );
    let events = run_named("edit", &deltas).await;
    assert_eq!(previews(&events), parse_events(escaped_patch));

    let pair = "{\"input\":\"[a.py#A1B2]\\nPUT 1.=1:\\n+\\uD83D\\uDE00\\n\"}";
    let pair_patch = "[a.py#A1B2]\nPUT 1.=1:\n+😀\n";
    assert_eq!(
        serde_json::from_str::<Value>(pair).unwrap()["input"].as_str(),
        Some(pair_patch)
    );
    let between = pair.find("\\uD83D").expect("high surrogate") + "\\uD83D".len();
    let events = run_named("edit", &split_once(pair, between)).await;
    assert_eq!(previews(&events), parse_events(pair_patch));
}

#[tokio::test]
async fn several_sections_and_parse_errors_stream() {
    let patch = "[a.py#A1B2]\nPUT 3.=3:\n+    return x\n[b.rs#00FF]\nCUT 2.=2\n";
    let json = args_json(patch);
    let events = run_named("edit", &split_once(&json, json.len() / 2)).await;
    let preview = previews(&events);
    assert_eq!(preview, parse_events(patch));
    let paths: Vec<&str> = preview
        .iter()
        .filter_map(|event| match event {
            PatchEvent::SectionStart { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(paths, ["a.py", "b.rs"]);

    let bad = "[a#0001]\nPUT 3.=4:\n-old\n";
    let bad_json = args_json(bad);
    let events = run_named("edit", &split_once(&bad_json, bad_json.find("-old").expect("row"))).await;
    let preview = previews(&events);
    assert_eq!(preview, parse_events(bad));
    assert!(preview.iter().any(|event| matches!(
        event,
        PatchEvent::Error { error } if error.kind == ParseErrorKind::DiffRows
    )));
    assert_same_result(&split_once(&bad_json, bad_json.len() / 2)).await;
}

#[tokio::test]
async fn malformed_json_is_a_preview_error_and_does_not_change_the_result() {
    let torn = split_once("{\"input\": \"hi\\u", "{\"input\": \"hi\\u".len());
    let mut chunks = torn;
    chunks.push("ZZ\"}".to_owned());
    let edit = run_named("edit", &chunks).await;
    let preview = previews(&edit);
    assert!(
        preview.iter().any(|event| matches!(
            event,
            PatchEvent::Error { error } if error.message.contains("invalid JSON") || error.message.contains("hex")
        )),
        "preview errors: {preview:?}"
    );
    assert_same_result(&chunks).await;

    let open = vec!["{\"input\": \"abc\\".to_owned()];
    let edit = run_named("edit", &open).await;
    assert!(previews(&edit).iter().any(|event| matches!(
        event,
        PatchEvent::Error { error } if error.kind == ParseErrorKind::Unexpected
    )));
    assert_same_result(&open).await;
}

#[tokio::test]
async fn non_edit_tools_emit_nothing() {
    let json = args_json("[a.py#A1B2]\nPUT 1.=1:\n+ok\n");
    let deltas = split_once(&json, 8);
    let read = run_named("read", &deltas).await;
    assert!(
        read.iter()
            .all(|event| !matches!(event, AgentEvent::PatchPreview { .. }))
    );
    let edit = run_named("edit", &deltas).await;
    assert!(!previews(&edit).is_empty());
    assert_eq!(result_facts(&edit), result_facts(&read));
}

#[tokio::test]
async fn oversized_preview_stops_without_changing_the_tool_result() {
    let mut patch = String::from("[a.py#A1B2]\nPUT 1.=1:\n");
    while patch.len() <= PREVIEW_BYTE_CAP {
        patch.push_str("+x\n");
    }
    let json = args_json(&patch);
    let head = json.floor_char_boundary(48);
    let deltas = vec![json[..head].to_owned(), json[head..].to_owned()];
    let edit = run_named("edit", &deltas).await;
    let preview = previews(&edit);
    let errors: Vec<_> = preview
        .iter()
        .filter(|event| {
            matches!(
                event,
                PatchEvent::Error { error } if error.message.contains("edit preview stopped")
            )
        })
        .collect();
    assert_eq!(errors.len(), 1, "preview events: {preview:?}");
    assert_same_result(&deltas).await;
}
