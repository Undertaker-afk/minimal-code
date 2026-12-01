mod common;

use std::sync::{Arc, Mutex};

use common::*;
use mc_agent::{
    AgentConfig, AgentEvent, AssistantBlock, CallRecord, CallResult, CompactionConfig, CompactionOutcome,
    CompactionRecord, Entry, EvidenceHandle, FinishReason, InvalidationOutcome, RestoredTotals, SeenInvalidator,
    ToolResult, Transcript, WireFormat, testing::Script,
};
use mc_llm::{ContentBlock, Event, Message, OpaqueBlock, StopReason};
use serde_json::json;

struct RecordingInvalidator {
    forgotten: Mutex<Vec<EvidenceHandle>>,
    still_live: Mutex<Vec<EvidenceHandle>>,
    untracked: Mutex<Vec<String>>,
    outcome: InvalidationOutcome,
}

impl RecordingInvalidator {
    fn enforcing() -> Arc<Self> {
        Arc::new(Self {
            forgotten: Mutex::new(Vec::new()),
            still_live: Mutex::new(Vec::new()),
            untracked: Mutex::new(Vec::new()),
            outcome: InvalidationOutcome::Enforced,
        })
    }

    fn deferring(reason: &str) -> Arc<Self> {
        Arc::new(Self {
            forgotten: Mutex::new(Vec::new()),
            still_live: Mutex::new(Vec::new()),
            untracked: Mutex::new(Vec::new()),
            outcome: InvalidationOutcome::Deferred {
                reason: reason.to_owned(),
            },
        })
    }
}

impl SeenInvalidator for RecordingInvalidator {
    fn invalidate_compacted(
        &self,
        forgotten: &[EvidenceHandle],
        still_live: &[EvidenceHandle],
        untracked_file_paths: &[String],
    ) -> InvalidationOutcome {
        self.forgotten.lock().unwrap().extend(forgotten.iter().cloned());
        self.still_live.lock().unwrap().extend(still_live.iter().cloned());
        self.untracked
            .lock()
            .unwrap()
            .extend(untracked_file_paths.iter().cloned());
        self.outcome.clone()
    }
}

fn tracked_read_tool(version_id: u32, tag: u16, ranges: Vec<(u32, u32)>) -> Arc<dyn mc_agent::Tool> {
    tool("read", Kind::Read, move |args, _| {
        let path = args["path"].as_str().unwrap_or("a.rs").to_owned();
        let ranges = ranges.clone();
        fut(async move {
            ToolResult::ok(format!("[{path}#{tag:04X}] lines")).with_evidence(vec![EvidenceHandle {
                path,
                version_id,
                tag,
                ranges,
            }])
        })
    })
}

fn non_file_tool(name: &'static str) -> Arc<dyn mc_agent::Tool> {
    tool(name, Kind::Plain, move |args, _| {
        fut(async move { ToolResult::ok(format!("ok:{} out://4", args["k"].as_str().unwrap_or(""))) })
    })
}

#[tokio::test]
async fn auto_compaction_triggers_at_80_percent_and_preserves_pairs_and_recent_user_intent() {
    let mut r = rig(
        vec![
            Script::new()
                .call("c1", "calc", r#"{"k":"one"}"#)
                .usage(450, 20)
                .stop(StopReason::ToolUse),
            Script::new()
                .text("first turn complete")
                .usage(500, 20)
                .stop(StopReason::EndTurn),
            Script::new()
                .call("c2", "calc", r#"{"k":"two"}"#)
                .usage(850, 20)
                .stop(StopReason::ToolUse),
            Script::new()
                .text("second turn complete")
                .usage(300, 10)
                .stop(StopReason::EndTurn),
        ],
        vec![non_file_tool("calc")],
        |cfg| {
            cfg.compaction = CompactionConfig {
                context_window: Some(1000),
                nudge_fraction: 0.40,
                compact_fraction: 0.80,
                keep_recent_user_turns: 1,
                keep_recent_entries: 4,
                min_compact_entries: 2,
            };
        },
    );

    let (summary1, events1) = run(&mut r.agent, "first user goal").await;
    assert_eq!(summary1.reason, FinishReason::Done);
    assert!(
        events1
            .iter()
            .any(|e| matches!(e, AgentEvent::Guard { kind, .. } if kind == "context_nudge"))
    );

    let (summary2, events2) = run(&mut r.agent, "second user intent").await;
    assert_eq!(summary2.reason, FinishReason::Done);
    assert!(
        events2
            .iter()
            .any(|e| matches!(e, AgentEvent::Guard { kind, .. } if kind == "compaction"))
    );

    // Check the request sent after compaction: it has the compaction summary + the preserved recent user intent + c2 pair.
    let reqs = r.provider.requests();
    let last_req = reqs.last().unwrap();
    let rendered = format!("{:?}", last_req.messages);
    assert!(rendered.contains("[COMPACTION SUMMARY"), "{rendered}");
    assert!(rendered.contains("second user intent"), "{rendered}");
    assert!(rendered.contains("c2"), "{rendered}");
    assert!(!rendered.contains("ok:one"), "{rendered}");
    assert_eq!(last_req.messages.len(), 4);
    r.agent.transcript().check_valid().unwrap();
}

#[tokio::test]
async fn compaction_defers_conservatively_when_file_evidence_cannot_be_invalidated() {
    // Case 1: tracked file evidence without any SeenInvalidator -> deferred.
    let mut r = rig(
        vec![
            Script::new()
                .call("c1", "read", r#"{"path":"src/a.rs"}"#)
                .usage(100, 10)
                .stop(StopReason::ToolUse),
            Script::new().text("done").usage(100, 10).stop(StopReason::EndTurn),
            Script::new().text("done2").usage(100, 10).stop(StopReason::EndTurn),
        ],
        vec![tracked_read_tool(1, 0x1A2B, vec![(1, 20)])],
        |_| {},
    );
    run(&mut r.agent, "read file").await;
    run(&mut r.agent, "next prompt").await;
    let outcome = r.agent.compact_now();
    assert!(matches!(outcome, CompactionOutcome::Deferred { .. }), "{outcome:?}");
    assert!(
        !r.agent
            .transcript()
            .entries()
            .iter()
            .any(|e| matches!(e, Entry::Compaction(_)))
    );

    // Case 2: untracked `"read"` tool without SeenInvalidator -> also conservatively deferred.
    let count = Arc::new(Mutex::new(0));
    let mut r_untracked = rig(
        vec![
            Script::new()
                .call("c1", "read", r#"{"path":"src/b.rs"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("ok").stop(StopReason::EndTurn),
            Script::new().text("ok2").stop(StopReason::EndTurn),
        ],
        vec![echo_read("read", count)],
        |_| {},
    );
    run(&mut r_untracked.agent, "first").await;
    run(&mut r_untracked.agent, "second").await;
    let outcome = r_untracked.agent.compact_now();
    assert!(matches!(outcome, CompactionOutcome::Deferred { .. }), "{outcome:?}");

    // Case 3: SeenInvalidator explicitly defers -> compaction is deferred.
    let inv = RecordingInvalidator::deferring("store unavailable");
    r.agent.set_seen_invalidator(inv);
    let outcome = r.agent.compact_now();
    assert_eq!(
        outcome,
        CompactionOutcome::Deferred {
            reason: "store unavailable".into()
        }
    );
}

#[tokio::test]
async fn compaction_invalidates_forgotten_evidence_while_passing_still_live_handles() {
    let mut r = rig(
        vec![
            Script::new()
                .call("c1", "read", r#"{"path":"src/a.rs"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("read a").stop(StopReason::EndTurn),
            Script::new()
                .call("c2", "read", r#"{"path":"src/b.rs"}"#)
                .stop(StopReason::ToolUse),
            Script::new().text("read b").stop(StopReason::EndTurn),
        ],
        vec![tracked_read_tool(7, 0xCAFE, vec![(1, 30)])],
        |_| {},
    );
    let inv = RecordingInvalidator::enforcing();
    r.agent.set_seen_invalidator(inv.clone());

    run(&mut r.agent, "turn one").await;
    run(&mut r.agent, "turn two").await;

    let outcome = r.agent.compact_now();
    assert_eq!(
        outcome,
        CompactionOutcome::Compacted {
            from: 0,
            to: 4,
            forgotten_evidence: 1
        }
    );
    let forgotten = inv.forgotten.lock().unwrap();
    let still_live = inv.still_live.lock().unwrap();
    assert_eq!(forgotten.len(), 1);
    assert_eq!(forgotten[0].path, "src/a.rs");
    assert_eq!(forgotten[0].tag, 0xCAFE);
    assert_eq!(still_live.len(), 1);
    assert_eq!(still_live[0].path, "src/b.rs");
}

#[tokio::test]
async fn compact_then_persist_and_restore_resumes_cleanly() {
    let mut first = rig(
        vec![
            Script::new()
                .call("c1", "calc", r#"{"k":"x"}"#)
                .usage(50, 10)
                .stop(StopReason::ToolUse),
            Script::new()
                .text("step 1 done")
                .usage(50, 10)
                .stop(StopReason::EndTurn),
            Script::new().text("step 2 ok").usage(50, 10).stop(StopReason::EndTurn),
        ],
        vec![non_file_tool("calc")],
        |_| {},
    );
    run(&mut first.agent, "initial goal").await;
    run(&mut first.agent, "continue with part 2").await;
    let outcome = first.agent.compact_now();
    assert!(matches!(outcome, CompactionOutcome::Compacted { from: 0, to: 4, .. }));

    // Roundtrip `(turn, Entry)` records through JSON and restore into a fresh Agent.
    let records: Vec<(u32, Entry)> = first
        .agent
        .transcript()
        .records()
        .map(|(n, e)| (n, e.clone()))
        .collect();
    let json = serde_json::to_string(&records).unwrap();
    let decoded: Vec<(u32, Entry)> = serde_json::from_str(&json).unwrap();
    let restored_transcript = Transcript::from_records(decoded).unwrap();
    let totals = RestoredTotals {
        turns: first.agent.turns(),
        usage: first.agent.usage(),
        usd: first.agent.spent_usd(),
    };

    let mut second = rig(
        vec![
            Script::new()
                .text("step 3 resumed")
                .usage(40, 5)
                .stop(StopReason::EndTurn),
        ],
        vec![non_file_tool("calc")],
        |_| {},
    );
    second.agent.restore(restored_transcript, totals).unwrap();
    run(&mut second.agent, "follow-up after restart").await;

    let req = &second.provider.requests()[0];
    let text = format!("{:?}", req.messages);
    assert!(text.contains("[COMPACTION SUMMARY range=0..4]"), "{text}");
    assert!(text.contains("initial goal"), "{text}");
    assert!(text.contains("continue with part 2"), "{text}");
    assert!(text.contains("follow-up after restart"), "{text}");
    assert!(!text.contains("ok:x"), "{text}");
    second.agent.transcript().check_valid().unwrap();
}

#[tokio::test]
async fn provider_scoped_opaque_replay_respects_wire_format_model_and_switch_boundary() {
    let anthropic_thinking = OpaqueBlock {
        value: json!({"type": "thinking", "thinking": "OPAQUE_ANTHROPIC", "signature": "sig-a"}),
    };
    let mut r = rig(
        vec![
            Script::new()
                .event(Event::ThinkingBlock(anthropic_thinking.clone()))
                .text("done 1")
                .stop(StopReason::EndTurn),
            Script::new().text("done 2").stop(StopReason::EndTurn),
        ],
        vec![],
        |cfg| {
            cfg.wire = WireFormat::Anthropic;
        },
    );
    run(&mut r.agent, "turn 1").await;
    run(&mut r.agent, "turn 2").await;
    assert!(matches!(r.agent.compact_now(), CompactionOutcome::Compacted { .. }));

    // Summary text never leaks opaque thinking contents.
    let compaction_entry = r
        .agent
        .transcript()
        .entries()
        .iter()
        .find_map(|e| match e {
            Entry::Compaction(c) => Some(c),
            _ => None,
        })
        .unwrap();
    assert!(!compaction_entry.summary.contains("OPAQUE_ANTHROPIC"));
    assert_eq!(compaction_entry.retained_opaque, vec![anthropic_thinking.clone()]);
    assert_eq!(compaction_entry.retained_format, Some(WireFormat::Anthropic));

    // Same wire format & same model replays the retained opaque block.
    let msgs_same = r.agent.transcript().lower(WireFormat::Anthropic);
    assert!(msgs_same.iter().any(|m| {
        matches!(m, Message::Assistant { content } if content.contains(&ContentBlock::Opaque(anthropic_thinking.clone())))
    }));

    // Different wire format suppresses the Anthropic opaque block.
    let msgs_other_wire = r.agent.transcript().lower(WireFormat::Responses);
    assert!(!format!("{msgs_other_wire:?}").contains("OPAQUE_ANTHROPIC"));

    // Switching models suppresses pre-switch compacted opaque blocks on subsequent requests.
    let next_provider = mc_agent::testing::ScriptedProvider::new(vec![
        Script::new().text("after switch").stop(StopReason::EndTurn).build(),
    ]);
    let mut next_cfg = AgentConfig::new("other-anthropic-model", "SYS");
    next_cfg.wire = WireFormat::Anthropic;
    r.agent.switch_model(next_provider.clone(), next_cfg).unwrap();
    run(&mut r.agent, "after model switch").await;
    let next_msgs = format!("{:?}", next_provider.requests()[0].messages);
    assert!(next_msgs.contains("[COMPACTION SUMMARY"), "{next_msgs}");
    assert!(!next_msgs.contains("OPAQUE_ANTHROPIC"), "{next_msgs}");

    // Restoring onto a different model (even with the same WireFormat) also suppresses model-scoped opaque blocks.
    let records: Vec<(u32, Entry)> = r.agent.transcript().records().map(|(n, e)| (n, e.clone())).collect();
    let mut restored_other_model = rig(
        vec![Script::new().text("restored").stop(StopReason::EndTurn)],
        vec![],
        |cfg| {
            cfg.model = "different-model".into();
            cfg.wire = WireFormat::Anthropic;
        },
    );
    restored_other_model
        .agent
        .restore(
            Transcript::from_records(records).unwrap(),
            RestoredTotals {
                turns: r.agent.turns(),
                usage: r.agent.usage(),
                usd: r.agent.spent_usd(),
            },
        )
        .unwrap();
    run(&mut restored_other_model.agent, "hello").await;
    let restored_msgs = format!("{:?}", restored_other_model.provider.requests()[0].messages);
    assert!(restored_msgs.contains("[COMPACTION SUMMARY"), "{restored_msgs}");
    assert!(!restored_msgs.contains("OPAQUE_ANTHROPIC"), "{restored_msgs}");
}

#[test]
fn transcript_compaction_rejects_split_tool_pairs_and_preserves_append_only_prefix() {
    let mut t = Transcript::new();
    t.push(Entry::User("go".into()));
    t.push(Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
        id: "c1".into(),
        name: "read".into(),
        args: json!({"path": "a.rs"}),
    })]));
    t.push(Entry::ToolResults {
        results: vec![CallResult {
            id: "c1".into(),
            text: "ok".into(),
            is_error: false,
        }],
        notes: vec![],
    });
    t.push(Entry::User("next".into()));

    // Splitting between Assistant(Call) [1] and ToolResults [2] is rejected.
    let err1 = t
        .compact(CompactionRecord {
            from: 0,
            to: 2,
            summary: "bad".into(),
            evidence: vec![],
            handles: vec![],
            retained_opaque: vec![],
            retained_format: None,
            retained_model: None,
        })
        .unwrap_err();
    assert!(err1.contains("between assistant tool calls and results"), "{err1}");

    let err2 = t
        .compact(CompactionRecord {
            from: 2,
            to: 4,
            summary: "bad".into(),
            evidence: vec![],
            handles: vec![],
            retained_opaque: vec![],
            retained_format: None,
            retained_model: None,
        })
        .unwrap_err();
    assert!(err2.contains("inside a tool-call group"), "{err2}");

    // Valid compaction [0..3) keeps append-only prefix for subsequent entries.
    t.compact(CompactionRecord {
        from: 0,
        to: 3,
        summary: "ok".into(),
        evidence: vec![],
        handles: vec![],
        retained_opaque: vec![],
        retained_format: None,
        retained_model: None,
    })
    .unwrap();
    let before = t.lower(WireFormat::Anthropic);
    t.push(Entry::Assistant(vec![AssistantBlock::Text("reply".into())]));
    let after = t.lower(WireFormat::Anthropic);
    assert_eq!(after[..before.len()], before[..]);
}
