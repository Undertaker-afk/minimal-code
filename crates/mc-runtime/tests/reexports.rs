//! A front-end depends on mc-runtime alone: every type needed to match events and read transcripts is re-exported
//! (frontend request 3). This file names them only through `mc_runtime`; a missing re-export fails to compile.

use mc_runtime::{
    AgentEvent, AssistantBlock, BudgetKind, CallRecord, CallResult, CommandResult, CommandState, ContentBlock, Entry,
    FinishReason, InjectKind, PatchEvent, PathKey, ResultOrigin, RunSummary, SessionEvent, StopReason, Tag, TagRef,
    TokenCount, ToolTokens, Usage, VersionId,
};

fn describe(event: &SessionEvent) -> &'static str {
    match event {
        SessionEvent::Agent { event, .. } => match event {
            AgentEvent::Finished { .. } => "finished",
            AgentEvent::PatchPreview { event, .. } => match event {
                PatchEvent::SectionStart { .. } => "section",
                _ => "patch",
            },
            _ => "agent",
        },
        _ => "other",
    }
}

#[test]
fn event_and_transcript_types_resolve_through_mc_runtime() {
    let _ = (
        Usage::default(),
        FinishReason::Done,
        InjectKind::Steer,
        CommandState::Exited,
        StopReason::EndTurn,
        BudgetKind::Usd,
        Tag(0xABCD),
        VersionId(1),
        PathKey("a.txt".into()),
    );
    let entry = Entry::Assistant(vec![
        AssistantBlock::Text("hi".into()),
        AssistantBlock::Call(CallRecord {
            id: "c1".into(),
            name: "read".into(),
            args: serde_json::json!({}),
        }),
    ]);
    assert!(matches!(entry, Entry::Assistant(ref blocks) if blocks.len() == 2));
    let result = CallResult {
        id: "c1".into(),
        text: "ok".into(),
        is_error: false,
    };
    assert!(!result.is_error);
    assert_eq!(describe(&SessionEvent::Closed), "other");
    let _: Option<(
        TokenCount,
        ToolTokens,
        ResultOrigin,
        RunSummary,
        CommandResult,
        TagRef,
        ContentBlock,
    )> = None;
}
