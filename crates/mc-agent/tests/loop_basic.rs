mod common;

use std::sync::{Arc, Mutex};

use common::*;
use mc_agent::{AgentConfig, AgentEvent, FinishReason, ResultOrigin, ToolResult, WireFormat, testing::Script};
use mc_llm::{CacheScope, ContentBlock, Message, StopReason};
use mc_tokens::LedgerEvent;
use serde_json::json;

fn count() -> Arc<Mutex<u32>> {
    Arc::new(Mutex::new(0))
}

#[tokio::test]
async fn plan_mode_blocks_mutation_until_build_is_selected() {
    let writes = count();
    let attempt = |id| Script::new().call(id, "write", "{}").stop(StopReason::ToolUse);
    let done = || Script::new().text("done").stop(StopReason::EndTurn);
    let mut r = rig(
        vec![attempt("a"), done(), attempt("b"), done()],
        vec![echo_read("write", writes.clone())],
        |_| {},
    );
    r.agent.set_plan_mode(true);
    let (_, events) = run(&mut r.agent, "Inspect").await;
    assert_eq!(*writes.lock().unwrap(), 0);
    assert!(events.iter().any(
        |event| matches!(event, AgentEvent::ToolResult { is_error: true, text, .. } if text.contains("Plan mode"))
    ));
    r.agent.set_plan_mode(false);
    run(&mut r.agent, "Apply").await;
    assert_eq!(*writes.lock().unwrap(), 1);
}

#[tokio::test]
async fn switching_models_preserves_history_but_drops_old_opaque_replay() {
    let mut r = rig(
        vec![
            Script::new()
                .event(mc_llm::Event::ThinkingBlock(mc_llm::OpaqueBlock {
                    value: json!({"secret": true}),
                }))
                .text("first answer")
                .stop(StopReason::EndTurn),
        ],
        vec![],
        |_| {},
    );
    run(&mut r.agent, "first prompt").await;
    let next =
        mc_agent::testing::ScriptedProvider::new(vec![Script::new().text("next").stop(StopReason::EndTurn).build()]);
    r.agent
        .switch_model(next.clone(), AgentConfig::new("next-model", "system"))
        .unwrap();
    run(&mut r.agent, "follow-up").await;
    let requests = next.requests();
    assert_eq!(requests[0].model, "next-model");
    let history = format!("{:?}", requests[0].messages);
    assert!(history.contains("first answer") && history.contains("first prompt"));
    assert!(!history.contains("secret"));
}

#[tokio::test]
async fn text_only_turn_finishes_done() {
    let mut r = rig(
        vec![
            Script::new()
                .text("hel")
                .text("lo")
                .usage(10, 5)
                .stop(StopReason::EndTurn),
        ],
        vec![],
        |_| {},
    );
    let (summary, events) = run(&mut r.agent, "hi").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(summary.turns, 1);
    assert_eq!(summary.usage.input, 10);
    assert_eq!(summary.usage.output, 5);
    let kinds: Vec<&str> = events
        .iter()
        .map(|e| match e {
            AgentEvent::TextDelta(_) => "text",
            AgentEvent::Usage { .. } => "usage",
            AgentEvent::TurnDone { .. } => "turn_done",
            AgentEvent::Finished(_) => "finished",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["text", "text", "usage", "turn_done", "finished"]);
    assert_eq!(r.agent.transcript().len(), 2);
}

#[tokio::test]
async fn multi_turn_tool_loop_batches_results_in_one_message() {
    let n = count();
    let mut r = rig(
        vec![
            Script::new()
                .text("reading")
                .call("a", "read", r#"{"p":"x"}"#)
                .call("b", "read", r#"{"p":"y"}"#)
                .usage(100, 20)
                .stop(StopReason::ToolUse),
            // Responses-style: calls present but the stop reason is EndTurn; tools must still run.
            Script::new()
                .call("c", "read", r#"{"p":"z"}"#)
                .usage(150, 10)
                .stop(StopReason::EndTurn),
            Script::new().text("done").usage(170, 3).stop(StopReason::EndTurn),
        ],
        vec![
            echo_read("zeta", count()),
            echo_read("read", n.clone()),
            echo_read("alpha", count()),
        ],
        |_| {},
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(summary.turns, 3);
    assert_eq!(*n.lock().unwrap(), 3);
    r.agent.transcript().check_valid().unwrap();
    assert_eq!(texts(&events, "a"), ["ok:x"]);

    let reqs = r.provider.requests();
    assert_eq!(reqs.len(), 3);
    // Both results of the first message arrive in ONE user message.
    assert_eq!(result_texts(&reqs[1].messages, 2), ["ok:x", "ok:y"]);
    // Frozen prefix: identical system + tool definitions, sorted by name, in every request.
    for q in &reqs {
        assert_eq!(q.system, reqs[0].system);
        assert_eq!(q.tools, reqs[0].tools);
    }
    let names: Vec<_> = reqs[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["alpha", "read", "zeta"]);
    // Append-only transcript: each request's messages extend the previous request's.
    for w in reqs.windows(2) {
        assert_eq!(w[1].messages[..w[0].messages.len()], w[0].messages[..]);
        assert!(w[1].messages.len() > w[0].messages.len());
    }
    // Breakpoints: last system block + the growing tail.
    let bps = &reqs[2].cache_breakpoints;
    assert_eq!(bps.len(), 2);
    assert_eq!(bps[0].scope, CacheScope::System);
    assert_eq!(bps[1].index, Some(reqs[2].messages.len() - 1));
}

#[tokio::test]
async fn responses_wire_lowers_to_function_items() {
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "read", r#"{"p":"x"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", count())],
        |c| c.wire = WireFormat::Responses,
    );
    run(&mut r.agent, "go").await;
    let reqs = r.provider.requests();
    assert!(matches!(&reqs[1].messages[2], Message::ToolResults { results, .. }
        if results.len() == 1 && results[0].tool_call_id == "a" && results[0].content == "ok:x"));
}

#[tokio::test]
async fn invalid_arguments_and_unknown_tools_become_error_results() {
    let n = count();
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "read", r#"{"p":"#)
                .call("b", "nope", "{}")
                .call("c", "read", r#"{"p":"ok"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("fine").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", n.clone())],
        |_| {},
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(*n.lock().unwrap(), 1, "only the valid call ran");
    let results = result_texts(&r.provider.requests()[1].messages, 2);
    assert!(results[0].starts_with("invalid arguments:"), "{results:?}");
    assert_eq!(results[1], "unknown tool `nope`; available: read");
    assert_eq!(results[2], "ok:ok");
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::ToolResult { id, origin: ResultOrigin::Rejected, is_error: true, .. } if id == "a"
    )));
    r.agent.transcript().check_valid().unwrap();
}

#[tokio::test]
async fn a_panicking_tool_does_not_take_the_loop_down() {
    let boom = tool("boom", Kind::Read, |_, _| fut(async { panic!("kaboom") }));
    let mut r = rig(
        vec![
            Script::new().call("a", "boom", "{}").stop(StopReason::ToolUse),
            Script::new().text("recovered").stop(StopReason::EndTurn),
        ],
        vec![boom],
        |_| {},
    );
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(
        result_texts(&r.provider.requests()[1].messages, 2),
        ["tool `boom` panicked"]
    );
}

#[tokio::test]
async fn stream_failure_ends_the_run_and_resume_retries() {
    let mut r = rig(
        vec![
            Script::new().text("partial").fail("boom"),
            Script::new().text("recovered").stop(StopReason::EndTurn),
        ],
        vec![],
        |_| {},
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert!(matches!(&summary.reason, FinishReason::Error(m) if m.contains("boom")));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
    // The partial response never entered the append-only transcript.
    assert_eq!(r.agent.transcript().len(), 1);

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let summary = r.agent.resume(&tx).await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(r.agent.transcript().len(), 2);
}

#[tokio::test]
async fn resume_with_nothing_to_resume_is_an_error() {
    let mut r = rig(vec![], vec![], |_| {});
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    assert!(matches!(r.agent.resume(&tx).await.reason, FinishReason::Error(_)));
}

#[tokio::test]
async fn truncated_response_never_runs_its_tool_calls() {
    let n = count();
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "read", r#"{"p":"x"}"#)
                .usage(10, 99)
                .stop(StopReason::MaxTokens),
            Script::new().text("smaller steps").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", n.clone())],
        |_| {},
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(*n.lock().unwrap(), 0);
    r.agent.transcript().check_valid().unwrap();
    // The dangling call is not replayed; the model is told why.
    let msgs = &r.provider.requests()[1].messages;
    assert!(matches!(&msgs[2], Message::System { content } if content.contains("output limit")));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::Guard { kind, .. } if kind == "truncated_calls"))
    );
}

#[tokio::test]
async fn repeated_truncation_gives_up() {
    let scripts = (0..3)
        .map(|i| {
            Script::new()
                .call(&format!("c{i}"), "read", "{}")
                .stop(StopReason::MaxTokens)
        })
        .collect();
    let n = count();
    let mut r = rig(scripts, vec![echo_read("read", n.clone())], |c| {
        c.max_truncation_retries = 1
    });
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Truncated);
    assert_eq!(summary.turns, 2);
    assert_eq!(*n.lock().unwrap(), 0);
}

#[tokio::test]
async fn truncated_text_without_calls_finishes_truncated() {
    let mut r = rig(
        vec![Script::new().text("cut off").stop(StopReason::MaxTokens)],
        vec![],
        |_| {},
    );
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Truncated);
}

#[tokio::test]
async fn refusal_never_runs_tools_and_stops() {
    let n = count();
    let mut r = rig(
        vec![Script::new().call("a", "read", "{}").stop(StopReason::Refusal)],
        vec![echo_read("read", n.clone())],
        |_| {},
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Refused);
    assert_eq!(*n.lock().unwrap(), 0);
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
    r.agent.transcript().check_valid().unwrap();
}

#[tokio::test]
async fn incomplete_and_unknown_stop_reasons_do_not_run_tools() {
    for stop in [
        StopReason::Other("incomplete".into()),
        StopReason::Other("mystery".into()),
    ] {
        let n = count();
        let mut r = rig(
            vec![Script::new().call("a", "read", "{}").stop(stop)],
            vec![echo_read("read", n.clone())],
            |c| c.max_truncation_retries = 0,
        );
        let (summary, _) = run(&mut r.agent, "go").await;
        assert!(matches!(
            summary.reason,
            FinishReason::Truncated | FinishReason::Error(_)
        ));
        assert_eq!(*n.lock().unwrap(), 0);
    }
}

#[tokio::test]
async fn ledger_records_requests_calls_results_and_the_task() {
    let mut r = rig(
        vec![
            Script::new()
                .call("a", "read", r#"{"p":"x"}"#)
                .usage(100, 10)
                .stop(StopReason::ToolUse),
            Script::new().text("done").usage(120, 4).stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", count())],
        |c| c.task_id = "t1".into(),
    );
    run(&mut r.agent, "go").await;
    let events = r.ledger.events();
    let reqs: Vec<_> = events.iter().filter(|e| matches!(e, LedgerEvent::Request(_))).collect();
    assert_eq!(reqs.len(), 2);
    let LedgerEvent::Request(first) = reqs[0] else {
        unreachable!()
    };
    assert_eq!((first.turn, first.model.as_str()), (1, "test-model"));
    assert_eq!((first.usage.input, first.usage.output), (100, 10));
    assert!(first.startup_tax.unwrap() > 0);
    assert!(first.latency_ms.is_some());
    let LedgerEvent::Call(call) = events.iter().find(|e| matches!(e, LedgerEvent::Call(_))).unwrap() else {
        unreachable!()
    };
    assert_eq!((call.tool.as_str(), call.ok), ("read", Some(true)));
    assert!(call.arg_tok.unwrap() > 0);
    let LedgerEvent::Result(res) = events.iter().find(|e| matches!(e, LedgerEvent::Result(_))).unwrap() else {
        unreachable!()
    };
    assert_eq!(res.kind.as_deref(), Some("ok"));
    let LedgerEvent::Task(task) = events.last().unwrap() else {
        panic!("task row last")
    };
    assert_eq!(
        (task.id.as_str(), task.done, task.turns, task.out),
        ("t1", Some(true), Some(2), Some(14))
    );
    let index = r.ledger.index();
    assert_eq!(index.requests, 2);
    assert_eq!(index.tools["read"].calls, 1);
}

#[tokio::test]
async fn tool_supplied_ledger_info_is_used() {
    let t = tool("edit", Kind::Plain, |_, _| {
        fut(async {
            ToolResult::ok("done").with_ledger(mc_agent::LedgerInfo {
                fmt: Some("linepatch".into()),
                ops: Some(2),
                recoveries: vec!["range_spelling".into()],
                result_tok: Some(7),
                ..Default::default()
            })
        })
    });
    let mut r = rig(
        vec![
            Script::new().call("a", "edit", "{}").stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![t],
        |_| {},
    );
    run(&mut r.agent, "go").await;
    let events = r.ledger.events();
    let LedgerEvent::Call(call) = events.iter().find(|e| matches!(e, LedgerEvent::Call(_))).unwrap() else {
        unreachable!()
    };
    assert_eq!(call.fmt.as_deref(), Some("linepatch"));
    assert_eq!(call.recoveries, ["range_spelling"]);
    let LedgerEvent::Result(res) = events.iter().find(|e| matches!(e, LedgerEvent::Result(_))).unwrap() else {
        unreachable!()
    };
    assert_eq!(res.tok, Some(7));
}

#[tokio::test]
async fn tool_progress_reaches_the_ui_but_not_the_model() {
    let t = tool("run", Kind::Plain, |_, ctx| {
        fut(async move {
            ctx.progress("50%");
            ToolResult::ok("final")
        })
    });
    let mut r = rig(
        vec![
            Script::new().call("a", "run", "{}").stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![t],
        |_| {},
    );
    let (_, events) = run(&mut r.agent, "go").await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolProgress { text, .. } if text == "50%"))
    );
    assert_eq!(result_texts(&r.provider.requests()[1].messages, 2), ["final"]);
}

#[test]
fn from_registry_takes_price_limits_and_wire() {
    let reg = mc_tokens::ModelRegistry::from_toml_str(
        r#"
[models."claude-opus-5-5"]
provider = "anthropic"
max_output = 128000
price = { input = 4.0, output = 20.0, cache_write = 5.0, cache_read = 0.20 }
tokenizer = "claude"
effort = "medium"
prompt_variant = "full"

[models."gpt-6-luna"]
provider = "tnt-flo"
"#,
    )
    .unwrap();
    let cfg = AgentConfig::from_registry(&reg, "claude-opus-5-5", Some("be nice".into())).unwrap();
    assert_eq!(cfg.max_tokens, 128_000);
    assert_eq!(cfg.price.unwrap().output, 20.0);
    assert_eq!(cfg.effort.as_deref(), Some("medium"));
    assert_eq!(cfg.wire, WireFormat::Anthropic);
    assert!(cfg.system_prompt.contains("be nice"));
    assert_eq!(cfg.tokenizer.as_ref().unwrap().name(), "claude");
    let luna = AgentConfig::from_registry(&reg, "gpt-6-luna", None).unwrap();
    assert_eq!(luna.wire, WireFormat::Responses);
    assert_eq!(luna.tokenizer.as_ref().unwrap().name(), "o200k_base");
    assert!(AgentConfig::from_registry(&reg, "missing", None).is_err());
}

#[test]
fn json_args_survive_unicode_in_transcript() {
    // The call args the model streamed are stored parsed; replay must be identical every request.
    let v = json!({"b": "é", "a": [1, 2]});
    assert_eq!(mc_agent::canonical_string(&v), r#"{"a":[1,2],"b":"é"}"#);
    let _ = ContentBlock::Text(String::new());
}

#[tokio::test]
async fn provider_retry_notices_become_retrying_events_without_touching_the_transcript() {
    let mut r = rig(
        vec![
            Script::new()
                .event(mc_llm::Event::Retrying(mc_llm::RetryNotice {
                    attempt: 1,
                    max_retries: 3,
                    delay_ms: 200,
                    reason: "HTTP 503".into(),
                }))
                .text("ok")
                .stop(StopReason::EndTurn),
        ],
        vec![],
        |_| {},
    );
    let (_, events) = run(&mut r.agent, "hi").await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Retrying { attempt: 1, max_retries: 3, delay_ms: 200, reason } if reason == "HTTP 503"
    )));
}
