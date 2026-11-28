mod common;

use std::sync::{Arc, Mutex};

use common::*;
use mc_agent::{
    Agent, AgentConfig, AgentError, AgentEvent, Budget, BudgetKind, FinishReason, NullLedger, ToolRegistry,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_tokens::ModelPrice;

/// Every response asks for one more read: the loop would run forever without a cap.
fn endless(n: usize, in_tok: u32, out_tok: u32) -> Vec<Script> {
    (0..n)
        .map(|i| {
            Script::new()
                .call(&format!("c{i}"), "read", &format!(r#"{{"p":"{i}"}}"#))
                .usage(in_tok, out_tok)
                .stop(StopReason::ToolUse)
        })
        .collect()
}

#[tokio::test]
async fn turn_cap_stops_after_executing_the_pending_calls() {
    let n = Arc::new(Mutex::new(0));
    let mut r = rig(endless(5, 10, 10), vec![echo_read("read", n.clone())], |c| {
        c.budget.max_turns = Some(2);
    });
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Budget(BudgetKind::Turns));
    assert_eq!(summary.turns, 2);
    assert_eq!(r.provider.requests().len(), 2);
    assert_eq!(r.provider.remaining(), 3);
    assert_eq!(
        *n.lock().unwrap(),
        2,
        "calls already paid for still run, keeping history valid"
    );
    r.agent.transcript().check_valid().unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::Guard { kind, .. } if kind == "budget_exhausted"))
    );
}

#[tokio::test]
async fn token_cap_counts_input_and_output() {
    let mut r = rig(
        endless(5, 80, 30),
        vec![echo_read("read", Arc::new(Mutex::new(0)))],
        |c| {
            c.budget.max_tokens = Some(200);
        },
    );
    let (summary, _) = run(&mut r.agent, "go").await;
    // 110 per request: the cap trips before the third request.
    assert_eq!(summary.reason, FinishReason::Budget(BudgetKind::Tokens));
    assert_eq!(summary.turns, 2);
}

#[tokio::test]
async fn dollar_cap_uses_the_model_price_and_warns_once_at_80_percent() {
    let price = ModelPrice {
        input: 1000.0,
        output: 1000.0,
        cache_write: 0.0,
        cache_read: 0.0,
    };
    // $1 per request (1000 tokens at $1000/MTok).
    let mut r = rig(
        endless(6, 1000, 0),
        vec![echo_read("read", Arc::new(Mutex::new(0)))],
        |c| {
            c.price = Some(price);
            c.budget.max_usd = Some(2.5);
        },
    );
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Budget(BudgetKind::Usd));
    assert_eq!(summary.turns, 3);
    assert!((summary.usd - 3.0).abs() < 1e-9);
    assert!((r.agent.spent_usd() - 3.0).abs() < 1e-9);
    let warnings: Vec<_> = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                AgentEvent::BudgetWarning {
                    kind: BudgetKind::Usd,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    // $ shows up in the ledger rows too.
    assert!(
        r.ledger
            .events()
            .iter()
            .any(|e| matches!(e, mc_tokens::LedgerEvent::Request(q) if q.usd == Some(1.0)))
    );
}

#[tokio::test]
async fn budget_is_per_session_not_per_run() {
    let mut r = rig(
        vec![
            Script::new().text("one").stop(StopReason::EndTurn),
            Script::new().text("two").stop(StopReason::EndTurn),
            Script::new().text("three").stop(StopReason::EndTurn),
        ],
        vec![],
        |c| c.budget.max_turns = Some(2),
    );
    assert_eq!(run(&mut r.agent, "a").await.0.reason, FinishReason::Done);
    assert_eq!(run(&mut r.agent, "b").await.0.reason, FinishReason::Done);
    let (summary, _) = run(&mut r.agent, "c").await;
    assert_eq!(summary.reason, FinishReason::Budget(BudgetKind::Turns));
    assert_eq!(r.provider.requests().len(), 2, "no request is sent once the cap is hit");
    // The refused prompt is still in the transcript, so raising the cap and resuming works.
    assert_eq!(r.agent.transcript().len(), 5);
}

#[test]
fn a_dollar_cap_without_a_price_is_rejected() {
    let provider = ScriptedProvider::new(vec![]);
    let mut cfg = AgentConfig::new("m", "SYS");
    cfg.budget = Budget {
        max_usd: Some(1.0),
        ..Budget::default()
    };
    let err = Agent::new(provider, ToolRegistry::new(), cfg, Arc::new(NullLedger)).err();
    assert_eq!(err, Some(AgentError::PriceRequired));
}
