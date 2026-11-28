//! Row identity, status and child-task reference (PLAN §21.2.1).

use std::fmt;

/// Stable id of one row. Ids are never reused when rows are reordered.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub u32);

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Opaque reference to a supervisor-owned child task.
///
/// The checklist stores this handle and never interprets it. It carries no
/// execution state and no approval: Git integration stays with the supervisor.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TaskRef(pub String);

impl TaskRef {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TaskRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for TaskRef {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for TaskRef {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Status of one row. `as_str` is the byte-stable form for events and JSONL.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Pending,
    InProgress,
    Done,
    Blocked,
}

impl Status {
    pub const ALL: [Status; 4] = [Self::Pending, Self::InProgress, Self::Done, Self::Blocked];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Done => "done",
            Self::Blocked => "blocked",
        }
    }

    /// Glyph for the compact one-line view: `tasks: 1✓ 2▶ 3· 4!`.
    pub fn glyph(self) -> char {
        match self {
            Self::Pending => '·',
            Self::InProgress => '▶',
            Self::Done => '✓',
            Self::Blocked => '!',
        }
    }

    /// A verified step is terminal; retrying it means adding a new row.
    pub fn can_transition_to(self, to: Status) -> bool {
        self != Self::Done || to == Self::Done
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One inspectable, user-editable step of the current session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChecklistItem {
    pub id: ItemId,
    pub title: String,
    pub status: Status,
    /// Verification result. Required when `status` is `done`.
    pub evidence: Option<String>,
    /// Reason the step is stuck. Required when `status` is `blocked`.
    pub blocker: Option<String>,
    /// Child task this row follows; never an approval to integrate.
    pub task_ref: Option<TaskRef>,
}

impl ChecklistItem {
    pub fn new(id: ItemId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            status: Status::Pending,
            evidence: None,
            blocker: None,
            task_ref: None,
        }
    }

    /// One compact row for the full view: `1✓ parse ops`.
    pub fn render(&self) -> String {
        format!("{}{} {}", self.id, self.status.glyph(), self.title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_and_glyphs_are_stable() {
        let expected = [
            (Status::Pending, "pending", '·'),
            (Status::InProgress, "in_progress", '▶'),
            (Status::Done, "done", '✓'),
            (Status::Blocked, "blocked", '!'),
        ];
        for (status, name, glyph) in expected {
            assert_eq!(status.as_str(), name);
            assert_eq!(status.to_string(), name);
            assert_eq!(status.glyph(), glyph);
        }
    }

    #[test]
    fn done_is_terminal_but_other_states_interchange() {
        assert!(Status::Pending.can_transition_to(Status::Done));
        assert!(Status::Blocked.can_transition_to(Status::InProgress));
        assert!(Status::InProgress.can_transition_to(Status::Pending));
        assert!(Status::Done.can_transition_to(Status::Done));
        assert!(!Status::Done.can_transition_to(Status::InProgress));
        assert!(!Status::Done.can_transition_to(Status::Blocked));
    }

    #[test]
    fn item_renders_id_glyph_and_title() {
        let mut item = ChecklistItem::new(ItemId(7), "parse ops");
        item.status = Status::InProgress;
        assert_eq!(item.render(), "7▶ parse ops");
    }
}
