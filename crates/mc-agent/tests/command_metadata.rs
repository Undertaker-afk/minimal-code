mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use mc_agent::{AgentEvent, CommandResult, CommandState, ToolResult, testing::Script};
use mc_llm::StopReason;

#[tokio::test]
async fn command_metadata_reaches_tool_result_events_unchanged() {
    let expected = CommandResult::exited(7, Duration::from_millis(2_500), true);
    let captured = expected.clone();
    let command_tool = tool("run", Kind::Plain, move |_, _| {
        let meta = captured.clone();
        fut(async move { ToolResult::ok("exit 7 · 2.5s\nfailed").with_command(meta) })
    });
    let mut r = rig(
        vec![
            Script::new().call("c1", "run", "{}").stop(StopReason::ToolUse),
            Script::new().text("done").stop(StopReason::EndTurn),
        ],
        vec![command_tool],
        |_| {},
    );
    let (_, events) = run(&mut r.agent, "run the build").await;
    let seen = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ToolResult { command, .. } => command.clone(),
            _ => None,
        })
        .expect("a tool result event");
    assert_eq!(seen, expected);
    assert_eq!(seen.state, CommandState::Exited);
    assert_eq!(seen.exit_code, Some(7));
    assert!(seen.truncated);
}

#[tokio::test]
async fn non_command_and_guarded_results_have_no_command_metadata() {
    let reads = Arc::new(std::sync::Mutex::new(0));
    let mut r = rig(
        vec![
            Script::new().call("c1", "read", "{}").stop(StopReason::ToolUse),
            Script::new().text("done").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", reads)],
        |_| {},
    );
    let (_, events) = run(&mut r.agent, "read a file").await;
    let results: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::ToolResult { .. }))
        .collect();
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], AgentEvent::ToolResult { command: None, .. }));
}
