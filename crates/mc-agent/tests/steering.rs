mod common;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use common::*;
use mc_agent::{AgentEvent, AgentHandle, AssistantBlock, Entry, FinishReason, InjectKind, ToolResult, testing::Script};
use mc_llm::{ContentBlock, Message, StopReason};
use mc_tokens::LedgerEvent;
use tokio::time::timeout;

type Shared = Arc<Mutex<Option<AgentHandle>>>;

fn handle_slot() -> Shared {
    Arc::new(Mutex::new(None))
}

fn handle_of(slot: &Shared) -> AgentHandle {
    slot.lock().unwrap().clone().expect("handle installed")
}

/// Sets `flag` when dropped: proves a tool future was dropped on cancel.
struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn cancel_during_streaming_synthesizes_results_for_finished_calls() {
    let mut r = rig(
        vec![
            Script::new()
                .text("looking")
                .call("c1", "read", r#"{"p":"x"}"#)
                .call_start("c2", "read")
                .args_delta("c2", "{\"p\"")
                .hang(),
            Script::new().text("fresh start").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", Arc::new(Mutex::new(0)))],
        |_| {},
    );
    let handle = r.agent.handle();
    let (summary, events) = timeout(
        Duration::from_secs(10),
        run_with(&mut r.agent, "go", |e| {
            if matches!(e, AgentEvent::ToolArgsDelta { id, .. } if id == "c2") {
                handle.cancel();
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(summary.reason, FinishReason::Interrupted);
    assert_eq!(texts(&events, "c1"), ["interrupted by user; not run"]);
    assert!(
        texts(&events, "c2").is_empty(),
        "the unfinished call is dropped, not replayed"
    );

    let entries = r.agent.transcript().entries();
    let Entry::Assistant(blocks) = &entries[1] else {
        panic!("assistant entry")
    };
    assert_eq!(
        blocks.iter().filter(|b| matches!(b, AssistantBlock::Call(_))).count(),
        1
    );
    r.agent.transcript().check_valid().unwrap();

    // The session keeps working: the next request carries a valid history.
    let (s2, _) = run(&mut r.agent, "again").await;
    assert_eq!(s2.reason, FinishReason::Done);
    let reqs = r.provider.requests();
    assert_eq!(result_texts(&reqs[1].messages, 2), ["interrupted by user; not run"]);
    assert!(
        matches!(&reqs[1].messages[3], Message::User { content } if content == &[ContentBlock::Text("again".into())])
    );
}

#[tokio::test]
async fn cancel_during_streaming_without_calls_keeps_the_partial_text() {
    let mut r = rig(vec![Script::new().text("half a thou").hang()], vec![], |_| {});
    let handle = r.agent.handle();
    let (summary, _) = timeout(
        Duration::from_secs(10),
        run_with(&mut r.agent, "go", |e| {
            if matches!(e, AgentEvent::TextDelta(_)) {
                handle.cancel();
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(summary.reason, FinishReason::Interrupted);
    let entries = r.agent.transcript().entries();
    assert!(matches!(&entries[1], Entry::Assistant(b) if b == &[AssistantBlock::Text("half a thou".into())]));
    r.agent.transcript().check_valid().unwrap();
}

#[tokio::test]
async fn cancel_with_nothing_streamed_leaves_the_transcript_alone() {
    let mut r = rig(vec![Script::new().hang()], vec![], |_| {});
    let handle = r.agent.handle();
    let rt = tokio::spawn({
        let handle = handle.clone();
        async move {
            while !handle.is_running() {
                tokio::task::yield_now().await;
            }
            handle.cancel();
        }
    });
    let (summary, _) = timeout(Duration::from_secs(10), run(&mut r.agent, "go")).await.unwrap();
    rt.await.unwrap();
    assert_eq!(summary.reason, FinishReason::Interrupted);
    assert_eq!(r.agent.transcript().len(), 1);
}

#[tokio::test]
async fn cancel_during_tools_keeps_finished_results_and_interrupts_the_rest() {
    let slot = handle_slot();
    let dropped = Arc::new(AtomicBool::new(false));
    let fast = tool("fast", Kind::Read, |_, _| fut(async { ToolResult::ok("fast-result") }));
    let slow = {
        let slot = Arc::clone(&slot);
        let dropped = Arc::clone(&dropped);
        tool("slow", Kind::Read, move |_, ctx| {
            let slot = Arc::clone(&slot);
            let flag = DropFlag(Arc::clone(&dropped));
            fut(async move {
                let _flag = flag;
                handle_of(&slot).cancel();
                // Never completes by itself; ctx.cancel also fires.
                ctx.cancel.cancelled().await;
                std::future::pending::<()>().await;
                ToolResult::ok("unreachable")
            })
        })
    };
    let write = tool("write", Kind::Write, |_, _| {
        fut(async { ToolResult::ok("must not run") })
    });
    let mut r = rig(
        vec![
            Script::new()
                .call("c1", "fast", r#"{"n":1}"#)
                .call("c2", "slow", "{}")
                .call("c3", "write", r#"{"path":"f"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("next").stop(StopReason::EndTurn),
        ],
        vec![fast, slow, write],
        |_| {},
    );
    *slot.lock().unwrap() = Some(r.agent.handle());
    let (summary, events) = timeout(Duration::from_secs(10), run(&mut r.agent, "go")).await.unwrap();
    assert_eq!(summary.reason, FinishReason::Interrupted);
    assert!(
        dropped.load(Ordering::SeqCst),
        "the running tool future was dropped before run returned"
    );
    assert_eq!(texts(&events, "c1"), ["fast-result"]);
    assert_eq!(texts(&events, "c2"), ["interrupted by user"]);
    assert_eq!(texts(&events, "c3"), ["interrupted by user; not run"]);
    r.agent.transcript().check_valid().unwrap();
    assert!(
        r.ledger
            .events()
            .iter()
            .any(|e| matches!(e, LedgerEvent::Guard(g) if g.kind == "interrupted" && g.dropped == Some(2)))
    );

    // History stays valid for the next request.
    let (s2, _) = run(&mut r.agent, "continue").await;
    assert_eq!(s2.reason, FinishReason::Done);
    assert_eq!(
        result_texts(&r.provider.requests()[1].messages, 2),
        ["fast-result", "interrupted by user", "interrupted by user; not run"]
    );
}

#[tokio::test]
async fn steer_is_delivered_with_the_current_tool_results() {
    let slot = handle_slot();
    let t = {
        let slot = Arc::clone(&slot);
        tool("read", Kind::Read, move |_, _| {
            let slot = Arc::clone(&slot);
            fut(async move {
                assert!(handle_of(&slot).steer("use foo instead"));
                ToolResult::ok("data")
            })
        })
    };
    let mut r = rig(
        vec![
            Script::new().call("a", "read", "{}").stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
        ],
        vec![t],
        |_| {},
    );
    *slot.lock().unwrap() = Some(r.agent.handle());
    let (summary, events) = run(&mut r.agent, "go").await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(summary.turns, 2, "no wasted turn");
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::UserMessage { text, kind: InjectKind::Steer } if text == "use foo instead"
    )));
    let msgs = &r.provider.requests()[1].messages;
    let Message::ToolResults { results, content } = &msgs[2] else {
        panic!()
    };
    assert_eq!(results.len(), 1);
    assert_eq!(content, &[ContentBlock::Text("use foo instead".into())]);
}

#[tokio::test]
async fn steer_when_the_model_is_about_to_stop_starts_another_round() {
    let mut r = rig(
        vec![
            Script::new().text("all done").stop(StopReason::EndTurn),
            Script::new().text("fixing").stop(StopReason::EndTurn),
        ],
        vec![],
        |_| {},
    );
    let handle = r.agent.handle();
    let (summary, _) = run_with(&mut r.agent, "go", |e| {
        if matches!(e, AgentEvent::TextDelta(t) if t == "all done") {
            assert!(handle.steer("also handle windows"));
        }
    })
    .await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(summary.turns, 2);
    let msgs = &r.provider.requests()[1].messages;
    assert!(
        matches!(&msgs[2], Message::User { content } if content == &[ContentBlock::Text("also handle windows".into())])
    );
}

#[tokio::test]
async fn queued_message_runs_after_the_task_finishes() {
    let mut r = rig(
        vec![
            Script::new().text("first").stop(StopReason::EndTurn),
            Script::new().text("second").stop(StopReason::EndTurn),
        ],
        vec![],
        |_| {},
    );
    let handle = r.agent.handle();
    let (summary, events) = run_with(&mut r.agent, "go", |e| {
        if matches!(e, AgentEvent::TextDelta(t) if t == "first") {
            assert!(handle.queue("then do this"));
        }
    })
    .await;
    assert_eq!(summary.reason, FinishReason::Done);
    assert_eq!(summary.turns, 2);
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::UserMessage {
            kind: InjectKind::Queued,
            ..
        }
    )));
    let entries = r.agent.transcript().entries();
    assert!(matches!(&entries[2], Entry::User(t) if t == "then do this"));
    assert!(matches!(&entries[3], Entry::Assistant(_)));
}

#[tokio::test]
async fn queued_messages_wait_while_tools_keep_the_task_going() {
    let slot = handle_slot();
    let t = {
        let slot = Arc::clone(&slot);
        tool("read", Kind::Read, move |_, _| {
            let slot = Arc::clone(&slot);
            fut(async move {
                handle_of(&slot).queue("later");
                ToolResult::ok("data")
            })
        })
    };
    let mut r = rig(
        vec![
            Script::new().call("a", "read", "{}").stop(StopReason::ToolUse),
            Script::new().text("finished").stop(StopReason::EndTurn),
            Script::new().text("later done").stop(StopReason::EndTurn),
        ],
        vec![t],
        |_| {},
    );
    *slot.lock().unwrap() = Some(r.agent.handle());
    let (summary, _) = run(&mut r.agent, "go").await;
    assert_eq!(summary.turns, 3);
    // The queued text did not ride along with the tool results.
    let msgs = &r.provider.requests()[1].messages;
    assert_eq!(result_texts(msgs, 2).len(), 1);
    assert!(matches!(&msgs[2], Message::ToolResults { results, content } if results.len() == 1 && content.is_empty()));
}

#[tokio::test]
async fn interrupt_returns_undelivered_steering_to_the_caller() {
    let mut r = rig(vec![Script::new().text("x").hang()], vec![], |_| {});
    let handle = r.agent.handle();
    let (summary, _) = timeout(
        Duration::from_secs(10),
        run_with(&mut r.agent, "go", |e| {
            if matches!(e, AgentEvent::TextDelta(_)) {
                handle.steer("typed too late");
                handle.queue("and this");
                handle.cancel();
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(summary.reason, FinishReason::Interrupted);
    assert_eq!(summary.undelivered, ["typed too late", "and this"]);
}

#[test]
fn steering_an_idle_agent_is_refused() {
    let r = rig(vec![], vec![], |_| {});
    let h = r.agent.handle();
    assert!(!h.steer("x"));
    assert!(!h.queue("x"));
    h.cancel();
    assert!(!h.is_running());
}
