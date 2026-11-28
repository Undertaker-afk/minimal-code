mod common;

use std::sync::{Arc, Mutex};

use common::*;
use mc_agent::{AgentError, Entry, RestoredTotals, Transcript, testing::Script};
use mc_llm::{Message, StopReason};
use mc_tokens::Usage;

fn read_then_done(id: &str) -> [Script; 2] {
    [
        Script::new()
            .call(id, "read", r#"{"p":"x"}"#)
            .usage(10, 2)
            .stop(StopReason::ToolUse),
        Script::new().text("done").usage(10, 2).stop(StopReason::EndTurn),
    ]
}

#[tokio::test]
async fn entries_carry_the_turn_they_were_appended_in() {
    let [a, b] = read_then_done("c1");
    let [c, d] = read_then_done("c2");
    let mut r = rig(
        vec![a, b, c, d],
        vec![echo_read("read", Arc::new(Mutex::new(0)))],
        |_| {},
    );
    run(&mut r.agent, "first").await;
    run(&mut r.agent, "second").await;
    let turns: Vec<u32> = r.agent.transcript().records().map(|(n, _)| n).collect();
    // prompt, call, results, answer -- per run; the prompt carries the run's first request.
    assert_eq!(turns, [1, 1, 1, 2, 3, 3, 3, 4]);
}

#[tokio::test]
async fn restore_continues_the_conversation_and_the_turn_counter() {
    let [a, b] = read_then_done("c1");
    let mut first = rig(vec![a, b], vec![echo_read("read", Arc::new(Mutex::new(0)))], |_| {});
    run(&mut first.agent, "first").await;
    let records: Vec<(u32, Entry)> = first
        .agent
        .transcript()
        .records()
        .map(|(n, e)| (n, e.clone()))
        .collect();
    let totals = RestoredTotals {
        turns: first.agent.turns(),
        usage: first.agent.usage(),
        usd: first.agent.spent_usd(),
    };

    let [c, d] = read_then_done("c2");
    let mut second = rig(vec![c, d], vec![echo_read("read", Arc::new(Mutex::new(0)))], |_| {});
    second
        .agent
        .restore(Transcript::from_records(records.clone()).unwrap(), totals)
        .unwrap();
    assert_eq!(second.agent.turns(), 2);
    run(&mut second.agent, "second").await;
    assert_eq!(second.agent.turns(), 4);
    assert_eq!(second.agent.usage().input, 40);
    let request = &second.provider.requests()[0];
    // The restored history (4 entries) precedes the new prompt.
    assert_eq!(request.messages.len(), 5);
    assert!(matches!(&request.messages[4], Message::User { .. }));
    let turns: Vec<u32> = second.agent.transcript().records().map(|(n, _)| n).collect();
    assert_eq!(turns, [1, 1, 1, 2, 3, 3, 3, 4]);
}

#[tokio::test]
async fn restore_rejects_invalid_transcripts_and_keeps_the_agent() {
    let mut r = rig(vec![], vec![], |_| {});
    let future_turn = Transcript::from_records([(9, Entry::User("x".into()))]).unwrap();
    let err = r
        .agent
        .restore(
            future_turn,
            RestoredTotals {
                turns: 1,
                usage: Usage::default(),
                usd: 0.0,
            },
        )
        .unwrap_err();
    assert!(matches!(err, AgentError::InvalidTranscript(_)));
    assert!(r.agent.transcript().is_empty());
    assert_eq!(r.agent.turns(), 0);
}
