//! Recorded Build turn for frontend reducer tests.
//!
//! [`build_turn`] is plain [`SessionEvent`] values. It does not open a provider. The scripted session in
//! `tests/desktop.rs` is the source of the sequence: text, an approved `run` with [`CommandResult`], an edit,
//! then `Finished`. Absolute paths and process durations in a live run are replaced here with fixed stand-ins
//! (`cwd` of `.`, duration of 1 ms). The test compares a projection that ignores those fields.
//!
//! [`SessionEvent::ChatTitled`] is not part of this slice. It is detached and can arrive after `Finished`.
//! [`SessionEvent::ChangesUpdated`] follows the successful edit: one record, the full projection.

use std::path::PathBuf;
use std::time::Duration;

use mc_agent::{AgentEvent, CommandResult, FinishReason, ResultOrigin, RunSummary};
use mc_llm::StopReason;
use mc_tokens::Usage;

use mc_changes::{ChangeKind, FileSnapshot, UncommittedChange};

use crate::{ApprovalOutcome, ApprovalRequest, RunState, SessionEvent};

/// Prompt the host shows for this turn. The session does not echo it as an event.
pub const BUILD_TURN_PROMPT: &str = "Update note.txt, run a check, and edit it.";

pub const TURN_READ: &str = "I'll update the note.";
pub const TURN_RUN: &str = "Running the check.";
pub const TURN_EDIT: &str = "Editing the note.";
pub const TURN_DONE: &str = "Done.";

/// Exact command the approved `run` call executes.
pub const RUN_COMMAND: &str = "echo fixture-ok";

pub const READ_CALL: &str = "read1";
pub const RUN_CALL: &str = "run1";
pub const EDIT_CALL: &str = "edit1";

/// [`crate::ApprovalId`] of the single approval in [`build_turn`].
pub const APPROVAL_ID: u64 = 1;

const RUN_ID: u64 = 1;

/// One Build turn: read, approved command, edit, finished.
pub fn build_turn() -> Vec<SessionEvent> {
    let mut events = Vec::new();
    events.push(SessionEvent::RunStarted { run: RUN_ID });
    events.push(state(RunState::Running));
    events.extend(tool_turn(
        1,
        TURN_READ,
        READ_CALL,
        "read",
        r#"{"path":"note.txt"}"#,
        false,
        None,
    ));
    events.extend(tool_turn(
        2,
        TURN_RUN,
        RUN_CALL,
        "run",
        &format!(r#"{{"cmd":"{RUN_COMMAND}"}}"#),
        true,
        Some(CommandResult::exited(0, Duration::from_millis(1), false)),
    ));
    // The session sends `ChangesUpdated` immediately after the edit `ToolResult`, before `TurnDone`.
    let mut edit = tool_turn(
        3,
        TURN_EDIT,
        EDIT_CALL,
        "edit",
        r#"{"input":"[note.txt#0000]\nPUT 1.=1:\n+beta\n"}"#,
        false,
        None,
    );
    let edit_turn = edit.pop().expect("edit turn ends with TurnDone");
    edit.push(SessionEvent::ChangesUpdated {
        run: RUN_ID,
        call_id: EDIT_CALL.to_owned(),
        changes: vec![note_change()],
    });
    edit.push(edit_turn);
    events.extend(edit);
    events.push(agent(AgentEvent::TextDelta(TURN_DONE.to_owned())));
    events.push(usage(4));
    events.push(turn(4, Some(StopReason::EndTurn)));
    events.push(state(RunState::Finished));
    events.push(agent(AgentEvent::Finished(RunSummary {
        reason: FinishReason::Done,
        turns: 4,
        usage: Usage::default(),
        usd: 0.0,
        undelivered: Vec::new(),
    })));
    events
}

fn tool_turn(
    turn_n: u32,
    text: &str,
    id: &str,
    name: &str,
    args: &str,
    approval: bool,
    command: Option<CommandResult>,
) -> Vec<SessionEvent> {
    let mut events = vec![
        agent(AgentEvent::TextDelta(text.to_owned())),
        agent(AgentEvent::ToolStarted {
            id: id.to_owned(),
            name: name.to_owned(),
        }),
    ];
    events.extend(arg_deltas(id, args));
    events.push(usage(turn_n));
    // The tool asks before the scheduler's ToolRunning is forwarded onto the session channel.
    if approval {
        events.push(SessionEvent::ApprovalRequested(ApprovalRequest {
            kind: crate::ApprovalKind::Command,
            id: APPROVAL_ID,
            run: RUN_ID,
            call_id: id.to_owned(),
            command: RUN_COMMAND.to_owned(),
            reason: None,
            cwd: PathBuf::from("."),
        }));
        events.push(state(RunState::AwaitingApproval));
    }
    events.push(agent(AgentEvent::ToolRunning {
        id: id.to_owned(),
        name: name.to_owned(),
    }));
    if approval {
        events.push(SessionEvent::ApprovalResolved {
            run: RUN_ID,
            id: APPROVAL_ID,
            outcome: ApprovalOutcome::Allowed,
        });
        events.push(state(RunState::Running));
    }
    events.push(agent(AgentEvent::ToolResult {
        id: id.to_owned(),
        name: name.to_owned(),
        text: if command.is_some() {
            "exit 0\nfixture-ok".to_owned()
        } else {
            format!("{name} ok")
        },
        is_error: false,
        origin: ResultOrigin::Tool,
        command,
        tokens: None,
    }));
    events.push(turn(turn_n, Some(StopReason::ToolUse)));
    events
}

fn arg_deltas(id: &str, args: &str) -> [SessionEvent; 2] {
    let mid = args.len() / 2;
    let mid = (0..=mid).rev().find(|index| args.is_char_boundary(*index)).unwrap_or(0);
    [
        agent(AgentEvent::ToolArgsDelta {
            id: id.to_owned(),
            delta: args[..mid].to_owned(),
        }),
        agent(AgentEvent::ToolArgsDelta {
            id: id.to_owned(),
            delta: args[mid..].to_owned(),
        }),
    ]
}

fn note_change() -> UncommittedChange {
    UncommittedChange {
        call_id: EDIT_CALL.to_owned(),
        tool: "edit".to_owned(),
        kind: ChangeKind::Modified,
        old_path: Some("note.txt".to_owned()),
        new_path: Some("note.txt".to_owned()),
        before: Some(FileSnapshot::from_bytes(b"alpha\n".to_vec(), None, None)),
        after: Some(FileSnapshot::from_bytes(b"beta\n".to_vec(), None, None)),
        patch: String::new(),
        patch_bytes: 0,
        patch_lines: 0,
        added_lines: 1,
        removed_lines: 1,
        truncated: false,
        truncation_reason: None,
    }
}

fn agent(event: AgentEvent) -> SessionEvent {
    SessionEvent::Agent { run: RUN_ID, event }
}

fn state(state: RunState) -> SessionEvent {
    SessionEvent::RunState { run: RUN_ID, state }
}

fn usage(turn_n: u32) -> SessionEvent {
    agent(AgentEvent::Usage {
        turn: turn_n,
        usage: Usage::default(),
        usd: None,
    })
}

fn turn(turn_n: u32, stop: Option<StopReason>) -> SessionEvent {
    agent(AgentEvent::TurnDone { turn: turn_n, stop })
}
