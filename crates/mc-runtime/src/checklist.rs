//! Session checklist: the `plan` tool, user edits and the snapshot projection.
//!
//! The model sends a delta (`add`, `doing`, `done`, `blocked`). The tool result is one line
//! (`plan: 1✓ 2▶ 3·`, blocked `3✗`). [`crate::SessionEvent::ChecklistChanged`] carries the full
//! list for the UI and is not written into the transcript. A user edit queues one system note of
//! only the rows that changed; the next model request sees that note.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Mutex, MutexGuard},
};

use mc_checklist::{Checklist, ChecklistItem, ItemId, Op, Revision, Status, Update};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Frozen `plan` tool description. It is part of the cached tool prefix, so it stays constant.
pub(crate) const PLAN_DESCRIPTION: &str = "\
Update the session checklist with a delta and return one status line. \
Fields: add (titles), doing (one id now in progress), done (verified ids), \
blocked (objects with id and reason). Send only what changed; do not resend the list.";

/// JSON schema for the `plan` tool. Ids are the stable row numbers from earlier results.
pub(crate) fn plan_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "add": {"type": "array", "items": {"type": "string"}},
            "doing": {"type": "integer", "minimum": 1},
            "done": {"type": "array", "items": {"type": "integer", "minimum": 1}},
            "blocked": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "integer", "minimum": 1},
                        "reason": {"type": "string"}
                    },
                    "required": ["id", "reason"]
                }
            }
        },
        "additionalProperties": false
    })
}

/// What the UI and [`crate::Session::checklist`] see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChecklistView {
    pub revision: u64,
    pub items: Vec<ChecklistItem>,
}

impl ChecklistView {
    /// Full list, one compact row per line (`1· parse ops`).
    pub fn render(&self) -> String {
        self.items
            .iter()
            .map(ChecklistItem::render)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// One user edit of the checklist. The session applies it only at `expected_revision`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChecklistEdit {
    Add {
        title: String,
    },
    Rename {
        id: u32,
        title: String,
    },
    /// `done` needs evidence already on the row or in `evidence`. `blocked` needs a reason.
    SetStatus {
        id: u32,
        status: Status,
        evidence: Option<String>,
        blocker: Option<String>,
    },
    Reorder {
        ids: Vec<u32>,
    },
    Remove {
        id: u32,
    },
}

/// Why [`crate::Session::edit_checklist`] or the `plan` tool rejected a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChecklistError {
    Closed,
    StaleRevision { expected: u64, actual: u64 },
    UnknownItem(u32),
    DuplicateItem(u32),
    OrderLength { expected: usize, actual: usize },
    BadTransition { from: &'static str, to: &'static str },
    MissingEvidence,
    MissingBlocker,
    EmptyTitle,
    InvalidArgs(String),
}

impl fmt::Display for ChecklistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("the session is closed"),
            Self::StaleRevision { expected, actual } => {
                write!(f, "stale checklist revision: expected {expected}, actual {actual}")
            }
            Self::UnknownItem(id) => write!(f, "unknown item {id}"),
            Self::DuplicateItem(id) => write!(f, "duplicate item {id}"),
            Self::OrderLength { expected, actual } => {
                write!(f, "reorder needs {expected} ids, got {actual}")
            }
            Self::BadTransition { from, to } => write!(f, "cannot move {from} -> {to}"),
            Self::MissingEvidence => f.write_str("a done item needs evidence"),
            Self::MissingBlocker => f.write_str("a blocked item needs a reason"),
            Self::EmptyTitle => f.write_str("a checklist item needs a title"),
            Self::InvalidArgs(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ChecklistError {}

/// Result of one accepted user edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditOutcome {
    pub revision: u64,
    pub items: Vec<ChecklistItem>,
    /// Compact note for the next model request. `None` when no row text or order changed.
    pub note: Option<String>,
}

/// Persisted checklist. Missing on snapshots written before this field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistSnapshot {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub next_id: u32,
    #[serde(default)]
    pub items: Vec<ChecklistItemSnapshot>,
    /// User-edit notes not yet copied into the committed transcript.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_notes: Vec<String>,
}

impl ChecklistSnapshot {
    pub fn is_empty(&self) -> bool {
        self.revision == 0 && self.next_id == 0 && self.items.is_empty() && self.pending_notes.is_empty()
    }
}

/// One persisted row. Status names match [`Status::as_str`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItemSnapshot {
    pub id: u32,
    pub title: String,
    pub status: ChecklistItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_ref: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecklistItemStatus {
    #[default]
    Pending,
    InProgress,
    Done,
    Blocked,
}

struct Inner {
    list: Checklist,
    pending_notes: Vec<String>,
    /// Plan-tool updates waiting to be emitted after the matching tool result.
    notices: VecDeque<ChecklistView>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            list: Checklist::new(),
            pending_notes: Vec::new(),
            notices: VecDeque::new(),
        }
    }
}

/// Checklist shared by the session and the `plan` tool.
pub(crate) struct ChecklistBoard {
    inner: Mutex<Inner>,
}

impl ChecklistBoard {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(crate) fn view(&self) -> ChecklistView {
        view_of(&self.lock().list)
    }

    pub(crate) fn pending_notes(&self) -> Vec<String> {
        self.lock().pending_notes.clone()
    }

    pub(crate) fn clear_pending_notes(&self) {
        self.lock().pending_notes.clear();
    }

    pub(crate) fn to_snapshot(&self) -> ChecklistSnapshot {
        let inner = self.lock();
        if inner.list.items().is_empty() && inner.list.revision().0 == 0 && inner.pending_notes.is_empty() {
            return ChecklistSnapshot::default();
        }
        ChecklistSnapshot {
            revision: inner.list.revision().0,
            next_id: inner.list.next_id(),
            items: inner.list.items().iter().map(item_to_snap).collect(),
            pending_notes: inner.pending_notes.clone(),
        }
    }

    pub(crate) fn install(&self, snap: &ChecklistSnapshot) -> Result<(), ChecklistError> {
        let list = if snap.is_empty() {
            Checklist::new()
        } else {
            let items = snap.items.iter().map(item_from_snap).collect::<Result<Vec<_>, _>>()?;
            Checklist::from_persisted(snap.revision, snap.next_id, items).map_err(map_err)?
        };
        let mut inner = self.lock();
        inner.list = list;
        inner.pending_notes.clone_from(&snap.pending_notes);
        inner.notices.clear();
        Ok(())
    }

    /// Apply one user edit. On success the pending-note queue includes `note` when rows changed.
    pub(crate) fn edit(&self, expected: u64, op: ChecklistEdit) -> Result<EditOutcome, ChecklistError> {
        let mut inner = self.lock();
        let before = inner.list.items().to_vec();
        let mut trial = inner.list.clone();
        apply_user(&mut trial, Revision(expected), op)?;
        let note = changed_note(&before, trial.items());
        if let Some(note) = &note {
            inner.pending_notes.push(note.clone());
        }
        let view = view_of(&trial);
        inner.list = trial;
        Ok(EditOutcome {
            revision: view.revision,
            items: view.items,
            note,
        })
    }

    /// Apply one `plan` delta. A bad id leaves the list untouched. The UI notice is queued
    /// until the session has forwarded the tool result, so the two events stay in order.
    pub(crate) fn apply_plan(&self, args: &Value) -> Result<String, ChecklistError> {
        let delta = parse_plan_delta(args)?;
        let mut inner = self.lock();
        if delta.is_empty() {
            return Ok(inner.list.plan_line());
        }
        let mut trial = inner.list.clone();
        apply_delta(&mut trial, &delta)?;
        let view = view_of(&trial);
        let line = trial.plan_line();
        inner.list = trial;
        inner.notices.push_back(view);
        Ok(line)
    }

    pub(crate) fn poll_notice(&self) -> Option<ChecklistView> {
        self.lock().notices.pop_front()
    }
}

struct PlanDelta {
    add: Vec<String>,
    doing: Option<u32>,
    done: Vec<u32>,
    blocked: Vec<(u32, String)>,
}

impl PlanDelta {
    fn is_empty(&self) -> bool {
        self.add.is_empty() && self.doing.is_none() && self.done.is_empty() && self.blocked.is_empty()
    }
}

fn parse_plan_delta(value: &Value) -> Result<PlanDelta, ChecklistError> {
    let Some(obj) = value.as_object() else {
        return Err(ChecklistError::InvalidArgs("plan arguments must be an object".into()));
    };
    Ok(PlanDelta {
        add: parse_titles(obj)?,
        doing: match obj.get("doing") {
            None => None,
            Some(value) => Some(parse_id(value, "doing")?),
        },
        done: parse_id_list(obj, "done")?,
        blocked: parse_blocked(obj)?,
    })
}

fn parse_titles(obj: &Map<String, Value>) -> Result<Vec<String>, ChecklistError> {
    let Some(value) = obj.get("add") else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(ChecklistError::InvalidArgs("add must be an array of titles".into()));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| ChecklistError::InvalidArgs("add must be an array of titles".into()))
        })
        .collect()
}

fn parse_id_list(obj: &Map<String, Value>, field: &str) -> Result<Vec<u32>, ChecklistError> {
    let Some(value) = obj.get(field) else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(ChecklistError::InvalidArgs(format!("{field} must be an array of ids")));
    };
    items.iter().map(|item| parse_id(item, field)).collect()
}

fn parse_blocked(obj: &Map<String, Value>) -> Result<Vec<(u32, String)>, ChecklistError> {
    let Some(value) = obj.get("blocked") else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(ChecklistError::InvalidArgs(
            "blocked must be an array of {id, reason}".into(),
        ));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(row) = item.as_object() else {
            return Err(ChecklistError::InvalidArgs(
                "blocked must be an array of {id, reason}".into(),
            ));
        };
        let id = row
            .get("id")
            .map(|value| parse_id(value, "blocked.id"))
            .transpose()?
            .ok_or_else(|| ChecklistError::InvalidArgs("blocked item needs an id".into()))?;
        let reason = row
            .get("reason")
            .and_then(Value::as_str)
            .ok_or_else(|| ChecklistError::InvalidArgs("blocked item needs a reason".into()))?
            .to_owned();
        out.push((id, reason));
    }
    Ok(out)
}

fn parse_id(value: &Value, field: &str) -> Result<u32, ChecklistError> {
    let Some(id) = value.as_u64() else {
        return Err(ChecklistError::InvalidArgs(format!("{field} must be an item id")));
    };
    u32::try_from(id).map_err(|_| ChecklistError::InvalidArgs(format!("{field} must be an item id")))
}

fn apply_delta(list: &mut Checklist, delta: &PlanDelta) -> Result<(), ChecklistError> {
    for title in &delta.add {
        let title = require_title(title)?;
        let revision = list.revision();
        list.apply(
            revision,
            Op::Add {
                title,
                status: Status::Pending,
                task_ref: None,
            },
        )
        .map_err(map_err)?;
    }
    for id in &delta.done {
        let revision = list.revision();
        list.apply(
            revision,
            Op::Update {
                id: ItemId(*id),
                changes: vec![Update::Evidence("done".into()), Update::Status(Status::Done)],
            },
        )
        .map_err(map_err)?;
    }
    for (id, reason) in &delta.blocked {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(ChecklistError::MissingBlocker);
        }
        let revision = list.revision();
        list.apply(
            revision,
            Op::Update {
                id: ItemId(*id),
                changes: vec![Update::Blocker(reason.to_owned()), Update::Status(Status::Blocked)],
            },
        )
        .map_err(map_err)?;
    }
    if let Some(id) = delta.doing {
        let revision = list.revision();
        list.apply(
            revision,
            Op::Update {
                id: ItemId(id),
                changes: vec![Update::Status(Status::InProgress)],
            },
        )
        .map_err(map_err)?;
    }
    Ok(())
}

fn apply_user(list: &mut Checklist, expected: Revision, op: ChecklistEdit) -> Result<(), ChecklistError> {
    let mapped = match op {
        ChecklistEdit::Add { title } => Op::Add {
            title: require_title(&title)?,
            status: Status::Pending,
            task_ref: None,
        },
        ChecklistEdit::Rename { id, title } => Op::Update {
            id: ItemId(id),
            changes: vec![Update::Title(require_title(&title)?)],
        },
        ChecklistEdit::SetStatus {
            id,
            status,
            evidence,
            blocker,
        } => {
            let mut changes = Vec::new();
            if let Some(evidence) = evidence {
                if status == Status::Done && evidence.trim().is_empty() {
                    return Err(ChecklistError::MissingEvidence);
                }
                changes.push(Update::Evidence(evidence));
            }
            if let Some(blocker) = blocker {
                if status == Status::Blocked && blocker.trim().is_empty() {
                    return Err(ChecklistError::MissingBlocker);
                }
                changes.push(Update::Blocker(blocker));
            }
            changes.push(Update::Status(status));
            Op::Update {
                id: ItemId(id),
                changes,
            }
        }
        ChecklistEdit::Reorder { ids } => Op::Reorder {
            ids: ids.into_iter().map(ItemId).collect(),
        },
        ChecklistEdit::Remove { id } => Op::Remove { id: ItemId(id) },
    };
    list.apply(expected, mapped).map_err(map_err)?;
    Ok(())
}

fn require_title(title: &str) -> Result<String, ChecklistError> {
    let title = title.trim();
    if title.is_empty() {
        Err(ChecklistError::EmptyTitle)
    } else {
        Ok(title.to_owned())
    }
}

fn changed_note(before: &[ChecklistItem], after: &[ChecklistItem]) -> Option<String> {
    let mut parts = Vec::new();
    for item in before {
        if !after.iter().any(|row| row.id == item.id) {
            parts.push(format!("removed {}", item.render()));
        }
    }
    for item in after {
        let previous = before.iter().find(|row| row.id == item.id);
        let moved = previous.is_some()
            && before.iter().position(|row| row.id == item.id) != after.iter().position(|row| row.id == item.id);
        let changed = match previous {
            None => true,
            Some(previous) => previous != item || moved,
        };
        if changed {
            parts.push(row_text(item));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("checklist: {}", parts.join("; ")))
    }
}

fn row_text(item: &ChecklistItem) -> String {
    let mut text = item.render();
    let extra = match item.status {
        Status::Blocked => item.blocker.as_deref(),
        Status::Done => item.evidence.as_deref(),
        Status::Pending | Status::InProgress => None,
    };
    if let Some(extra) = extra.filter(|text| !text.is_empty()) {
        text.push_str(": ");
        text.push_str(&extra.replace('\n', " "));
    }
    text.replace('\n', " ")
}

fn view_of(list: &Checklist) -> ChecklistView {
    ChecklistView {
        revision: list.revision().0,
        items: list.items().to_vec(),
    }
}

fn map_err(err: mc_checklist::Error) -> ChecklistError {
    use mc_checklist::Error::*;
    match err {
        StaleRevision { expected, actual } => ChecklistError::StaleRevision {
            expected: expected.0,
            actual: actual.0,
        },
        UnknownItem(id) => ChecklistError::UnknownItem(id.0),
        DuplicateItem(id) => ChecklistError::DuplicateItem(id.0),
        OrderLength { expected, actual } => ChecklistError::OrderLength { expected, actual },
        BadTransition { from, to } => ChecklistError::BadTransition {
            from: from.as_str(),
            to: to.as_str(),
        },
        MissingEvidence => ChecklistError::MissingEvidence,
        MissingBlocker => ChecklistError::MissingBlocker,
        InvalidJournal { .. } => ChecklistError::InvalidArgs(err.to_string()),
    }
}

fn item_to_snap(item: &ChecklistItem) -> ChecklistItemSnapshot {
    ChecklistItemSnapshot {
        id: item.id.0,
        title: item.title.clone(),
        status: match item.status {
            Status::Pending => ChecklistItemStatus::Pending,
            Status::InProgress => ChecklistItemStatus::InProgress,
            Status::Done => ChecklistItemStatus::Done,
            Status::Blocked => ChecklistItemStatus::Blocked,
        },
        evidence: item.evidence.clone(),
        blocker: item.blocker.clone(),
        task_ref: item.task_ref.as_ref().map(|task| task.as_str().to_owned()),
    }
}

pub(crate) fn item_from_snap(item: &ChecklistItemSnapshot) -> Result<ChecklistItem, ChecklistError> {
    let status = match item.status {
        ChecklistItemStatus::Pending => Status::Pending,
        ChecklistItemStatus::InProgress => Status::InProgress,
        ChecklistItemStatus::Done => Status::Done,
        ChecklistItemStatus::Blocked => Status::Blocked,
    };
    Ok(ChecklistItem {
        id: ItemId(item.id),
        title: item.title.clone(),
        status,
        evidence: item.evidence.clone(),
        blocker: item.blocker.clone(),
        task_ref: item.task_ref.as_ref().map(|task| task.as_str().into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deltas_return_one_status_line() {
        let board = ChecklistBoard::new();
        let first = board.apply_plan(&json!({"add": ["a", "b"], "doing": 1})).unwrap();
        assert_eq!(first, "plan: 1▶ 2·");
        let notice = board.poll_notice().unwrap();
        assert_eq!(notice.revision, 3);
        assert_eq!(notice.items.len(), 2);
        assert_eq!(notice.items[0].status, Status::InProgress);

        let second = board.apply_plan(&json!({"done": [1], "doing": 2})).unwrap();
        assert_eq!(second, "plan: 1✓ 2▶");

        let third = board
            .apply_plan(&json!({"blocked": [{"id": 2, "reason": "no base"}]}))
            .unwrap();
        assert_eq!(third, "plan: 1✓ 2✗");
        let mut latest = board.poll_notice().unwrap();
        while let Some(next) = board.poll_notice() {
            latest = next;
        }
        let blocked = &latest.items[1];
        assert_eq!(blocked.status, Status::Blocked);
        assert_eq!(blocked.blocker.as_deref(), Some("no base"));
    }

    #[test]
    fn invalid_ids_and_bad_json_do_not_change_the_list() {
        let board = ChecklistBoard::new();
        board.apply_plan(&json!({"add": ["a", "b"], "doing": 1})).unwrap();
        let before = board.view();
        let err = board.apply_plan(&json!({"doing": 9})).unwrap_err();
        assert_eq!(err, ChecklistError::UnknownItem(9));
        assert_eq!(board.view(), before);
        assert!(board.poll_notice().is_some());
        assert!(board.poll_notice().is_none(), "a rejected delta queues no notice");

        let bad = board.apply_plan(&json!({"add": ["c"], "doing": 99})).unwrap_err();
        assert_eq!(bad, ChecklistError::UnknownItem(99));
        assert_eq!(board.view(), before, "a failed add is rolled back");

        assert_eq!(
            board.apply_plan(&json!("nope")).unwrap_err(),
            ChecklistError::InvalidArgs("plan arguments must be an object".into())
        );
        assert_eq!(
            board.apply_plan(&json!({"doing": "1"})).unwrap_err(),
            ChecklistError::InvalidArgs("doing must be an item id".into())
        );
        let rolled = board.apply_plan(&json!({"done": [1], "doing": 1})).unwrap_err();
        assert!(matches!(rolled, ChecklistError::BadTransition { .. }));
        assert_eq!(board.view(), before, "a failed transition rolls the whole delta back");
    }

    #[test]
    fn user_edits_reject_a_stale_revision_and_note_only_changed_rows() {
        let board = ChecklistBoard::new();
        let first = board.edit(0, ChecklistEdit::Add { title: "keep".into() }).unwrap();
        assert_eq!(first.revision, 1);
        assert_eq!(first.note.as_deref(), Some("checklist: 1· keep"));
        board
            .edit(
                1,
                ChecklistEdit::Add {
                    title: "change me".into(),
                },
            )
            .unwrap();
        let stale = board.edit(0, ChecklistEdit::Remove { id: 1 });
        assert_eq!(stale, Err(ChecklistError::StaleRevision { expected: 0, actual: 2 }));
        assert_eq!(board.view().items.len(), 2);

        let renamed = board
            .edit(
                2,
                ChecklistEdit::Rename {
                    id: 2,
                    title: "changed".into(),
                },
            )
            .unwrap();
        assert_eq!(renamed.note.as_deref(), Some("checklist: 2· changed"));
        assert!(!renamed.note.unwrap().contains("keep"));
        assert_eq!(
            board.pending_notes(),
            vec![
                "checklist: 1· keep".to_owned(),
                "checklist: 2· change me".to_owned(),
                "checklist: 2· changed".to_owned(),
            ]
        );
    }

    #[test]
    fn snapshot_round_trips_order_and_blocked_rows() {
        let board = ChecklistBoard::new();
        board.edit(0, ChecklistEdit::Add { title: "a".into() }).unwrap();
        board.edit(1, ChecklistEdit::Add { title: "b".into() }).unwrap();
        board.edit(2, ChecklistEdit::Add { title: "c".into() }).unwrap();
        board.edit(3, ChecklistEdit::Reorder { ids: vec![3, 1, 2] }).unwrap();
        board
            .edit(
                4,
                ChecklistEdit::SetStatus {
                    id: 3,
                    status: Status::Blocked,
                    evidence: None,
                    blocker: Some("no base".into()),
                },
            )
            .unwrap();
        let snap = board.to_snapshot();
        let json = serde_json::to_string(&snap).unwrap();
        let back: ChecklistSnapshot = serde_json::from_str(&json).unwrap();
        let restored = ChecklistBoard::new();
        restored.install(&back).unwrap();
        let view = restored.view();
        assert_eq!(view.revision, 5);
        assert_eq!(
            view.items.iter().map(|item| item.id.0).collect::<Vec<_>>(),
            vec![3, 1, 2]
        );
        assert_eq!(view.items[0].status, Status::Blocked);
        assert_eq!(view.items[0].blocker.as_deref(), Some("no base"));
        let added = restored.edit(5, ChecklistEdit::Add { title: "after".into() }).unwrap();
        assert_eq!(added.items.last().unwrap().id.0, 4);

        let empty: ChecklistSnapshot = serde_json::from_value(json!({})).unwrap();
        assert!(empty.is_empty());
    }
}
