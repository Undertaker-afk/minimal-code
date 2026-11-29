//! Record fields. Spellings match the `CHECK` constraints on `history_records`.

use std::fmt;

use crate::error::{Error, Result};
use crate::id::{AttemptId, EventKey, Seq, SessionId, TaskId};

/// Why a row was appended. Column `kind`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RecordKind {
    /// Phase or attempt changed.
    Transition,
    /// Budget or usage changed. Phase and attempt stay put.
    Usage,
    /// Sidebar detail changed (checks, diff, transcript, sandbox, branch, reason).
    Annotation,
}

impl RecordKind {
    pub const ALL: [RecordKind; 3] = [Self::Transition, Self::Usage, Self::Annotation];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transition => "transition",
            Self::Usage => "usage",
            Self::Annotation => "annotation",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == s)
    }
}

impl fmt::Display for RecordKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Task phase. Column `phase`. Names are the PLAN §21.3.1 states.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Queued,
    Starting,
    Running,
    WaitingInput,
    WaitingApproval,
    Cancelling,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}

impl Phase {
    pub const ALL: [Phase; 10] = [
        Self::Queued,
        Self::Starting,
        Self::Running,
        Self::WaitingInput,
        Self::WaitingApproval,
        Self::Cancelling,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
        Self::Interrupted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::WaitingInput => "waiting_input",
            Self::WaitingApproval => "waiting_approval",
            Self::Cancelling => "cancelling",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|phase| phase.as_str() == s)
    }

    /// Succeeded, failed, cancelled, and interrupted end the attempt.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Built-in worker role. Column `role`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Explore,
    Review,
    Implement,
}

impl Role {
    pub const ALL: [Role; 3] = [Self::Explore, Self::Review, Self::Implement];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explore => "explore",
            Self::Review => "review",
            Self::Implement => "implement",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == s)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Sandbox status shown when a task is selected. Column `sandbox`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sandbox {
    Off,
    Pending,
    Enforced,
    Unavailable,
}

impl Sandbox {
    pub const ALL: [Sandbox; 4] = [Self::Off, Self::Pending, Self::Enforced, Self::Unavailable];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Pending => "pending",
            Self::Enforced => "enforced",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sandbox| sandbox.as_str() == s)
    }
}

impl fmt::Display for Sandbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Check status shown when a task is selected. Column `checks`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Checks {
    None,
    Pending,
    Passed,
    Failed,
}

impl Checks {
    pub const ALL: [Checks; 4] = [Self::None, Self::Pending, Self::Passed, Self::Failed];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Pending => "pending",
            Self::Passed => "passed",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|checks| checks.as_str() == s)
    }
}

impl fmt::Display for Checks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Token and micro-dollar snapshot. Columns `reserved_*` and `spent_*`.
///
/// Spent cannot exceed reserved. Both sides must fit in a SQLite integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Budget {
    pub reserved_tokens: u64,
    pub spent_tokens: u64,
    pub reserved_usd_micros: u64,
    pub spent_usd_micros: u64,
}

impl Budget {
    pub(crate) fn checked(self) -> Result<Self> {
        for (field, value) in [
            ("reserved_tokens", self.reserved_tokens),
            ("spent_tokens", self.spent_tokens),
            ("reserved_usd_micros", self.reserved_usd_micros),
            ("spent_usd_micros", self.spent_usd_micros),
        ] {
            if value > i64::MAX as u64 {
                return Err(Error::InvalidField {
                    field,
                    reason: "exceeds i64",
                });
            }
        }
        if self.spent_tokens > self.reserved_tokens {
            return Err(Error::InvalidField {
                field: "spent_tokens",
                reason: "exceeds reserved_tokens",
            });
        }
        if self.spent_usd_micros > self.reserved_usd_micros {
            return Err(Error::InvalidField {
                field: "spent_usd_micros",
                reason: "exceeds reserved_usd_micros",
            });
        }
        Ok(self)
    }
}

/// One append, before the store assigns `seq`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub event_key: EventKey,
    pub task_id: TaskId,
    pub attempt_id: AttemptId,
    pub recorded_at_ms: u64,
    pub kind: RecordKind,
    pub phase: Phase,
    pub role: Role,
    pub title: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub sandbox: Sandbox,
    pub branch: Option<String>,
    pub checks: Checks,
    pub budget: Budget,
    pub transcript_ref: Option<String>,
    pub diff_ref: Option<String>,
    pub reason: Option<String>,
}

/// One stored row. `seq` is assigned by the store (`mc_db::history::next_seq` on SQLite).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRecord {
    pub session_id: SessionId,
    pub seq: Seq,
    pub event_key: EventKey,
    pub task_id: TaskId,
    pub attempt_id: AttemptId,
    pub recorded_at_ms: u64,
    pub kind: RecordKind,
    pub phase: Phase,
    pub role: Role,
    pub title: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub sandbox: Sandbox,
    pub branch: Option<String>,
    pub checks: Checks,
    pub budget: Budget,
    pub transcript_ref: Option<String>,
    pub diff_ref: Option<String>,
    pub reason: Option<String>,
}

impl HistoryRecord {
    /// Payload identity used for idempotency. `seq` is not part of it.
    pub fn same_payload(&self, draft: &Draft) -> bool {
        self.event_key == draft.event_key
            && self.task_id == draft.task_id
            && self.attempt_id == draft.attempt_id
            && self.recorded_at_ms == draft.recorded_at_ms
            && self.kind == draft.kind
            && self.phase == draft.phase
            && self.role == draft.role
            && self.title == draft.title
            && self.model == draft.model
            && self.provider == draft.provider
            && self.sandbox == draft.sandbox
            && self.branch == draft.branch
            && self.checks == draft.checks
            && self.budget == draft.budget
            && self.transcript_ref == draft.transcript_ref
            && self.diff_ref == draft.diff_ref
            && self.reason == draft.reason
    }
}

/// Validate and normalize a [`Draft`] before persistence.
pub fn prepare(draft: Draft) -> Result<Draft> {
    if draft.recorded_at_ms > i64::MAX as u64 {
        return Err(Error::InvalidField {
            field: "recorded_at_ms",
            reason: "exceeds i64",
        });
    }
    Ok(Draft {
        event_key: draft.event_key,
        task_id: draft.task_id,
        attempt_id: draft.attempt_id,
        recorded_at_ms: draft.recorded_at_ms,
        kind: draft.kind,
        phase: draft.phase,
        role: draft.role,
        title: required_text("title", &draft.title, 200)?,
        model: optional_text("model", draft.model, 128)?,
        provider: optional_text("provider", draft.provider, 128)?,
        sandbox: draft.sandbox,
        branch: optional_text("branch", draft.branch, 256)?,
        checks: draft.checks,
        budget: draft.budget.checked()?,
        transcript_ref: optional_text("transcript_ref", draft.transcript_ref, 128)?,
        diff_ref: optional_text("diff_ref", draft.diff_ref, 128)?,
        reason: optional_text("reason", draft.reason, 500)?,
    })
}

fn required_text(field: &'static str, value: &str, max_chars: usize) -> Result<String> {
    if value.is_empty() || value.chars().all(char::is_whitespace) {
        return Err(Error::InvalidField { field, reason: "empty" });
    }
    text(field, value, max_chars)?;
    Ok(value.to_owned())
}

fn optional_text(field: &'static str, value: Option<String>, max_chars: usize) -> Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(value) => {
            if value.is_empty() {
                return Err(Error::InvalidField { field, reason: "empty" });
            }
            text(field, &value, max_chars)?;
            Ok(Some(value))
        }
    }
}

fn text(field: &'static str, value: &str, max_chars: usize) -> Result<()> {
    if value.chars().count() > max_chars {
        return Err(Error::InvalidField {
            field,
            reason: "too long",
        });
    }
    if value.chars().any(char::is_control) {
        return Err(Error::InvalidField {
            field,
            reason: "control character",
        });
    }
    Ok(())
}
