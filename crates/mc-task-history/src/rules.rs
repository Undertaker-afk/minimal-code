//! Append rules that SQLite `CHECK`s do not encode. Call [`check_append`] before insert.
//! A replay is decided by the idempotency lookup and does not reach this function.

use crate::error::{Error, Result};
use crate::record::{Draft, HistoryRecord, Phase, RecordKind};

/// Whether `draft` may follow `latest` (the task's current row, if any).
pub fn check_append(latest: Option<&HistoryRecord>, draft: &Draft) -> Result<()> {
    let Some(latest) = latest else {
        return if draft.kind == RecordKind::Transition && draft.phase == Phase::Queued {
            Ok(())
        } else {
            Err(Error::OpeningRequired)
        };
    };
    if draft.role != latest.role {
        return Err(Error::Frozen { field: "role" });
    }
    match draft.kind {
        RecordKind::Usage | RecordKind::Annotation => {
            if draft.phase != latest.phase {
                return Err(Error::Frozen { field: "phase" });
            }
            if draft.attempt_id != latest.attempt_id {
                return Err(Error::Frozen { field: "attempt_id" });
            }
            Ok(())
        }
        RecordKind::Transition => {
            if draft.attempt_id != latest.attempt_id {
                if !latest.phase.is_terminal() {
                    return Err(Error::AttemptStillOpen { phase: latest.phase });
                }
                if draft.phase != Phase::Queued {
                    return Err(Error::InvalidTransition {
                        from: latest.phase,
                        to: draft.phase,
                    });
                }
                return Ok(());
            }
            if latest.phase.is_terminal() {
                return Err(Error::AttemptClosed { phase: latest.phase });
            }
            if draft.phase == latest.phase {
                return Err(Error::NotATransition);
            }
            if can_follow(latest.phase, draft.phase) {
                Ok(())
            } else {
                Err(Error::InvalidTransition {
                    from: latest.phase,
                    to: draft.phase,
                })
            }
        }
    }
}

/// Legal same-attempt phase changes. A retry is not in this table: it is a new attempt at `queued`.
pub fn can_follow(from: Phase, to: Phase) -> bool {
    matches!(
        (from, to),
        (Phase::Queued, Phase::Starting | Phase::Cancelled)
            | (
                Phase::Starting,
                Phase::Running | Phase::Failed | Phase::Cancelled | Phase::Interrupted
            )
            | (
                Phase::Running,
                Phase::WaitingInput
                    | Phase::WaitingApproval
                    | Phase::Cancelling
                    | Phase::Succeeded
                    | Phase::Failed
                    | Phase::Cancelled
                    | Phase::Interrupted
            )
            | (
                Phase::WaitingInput,
                Phase::Running | Phase::Cancelling | Phase::Cancelled | Phase::Interrupted | Phase::Failed
            )
            | (
                Phase::WaitingApproval,
                Phase::Running | Phase::Cancelling | Phase::Cancelled | Phase::Interrupted | Phase::Failed
            )
            | (Phase::Cancelling, Phase::Cancelled | Phase::Interrupted | Phase::Failed)
    )
}
