//! Revision-checked delta operations, compact events and journal replay.
//!
//! Every accepted operation bumps the list revision by one and appends one
//! self-contained event. A caller sends its expected revision with each op;
//! a mismatch is rejected instead of silently overwriting another client.
//! Nothing here touches disk, transport, approvals or the UI.

use std::fmt;

use crate::item::{ChecklistItem, ItemId, Status, TaskRef};

/// Monotonic list version. Starts at zero for an empty checklist.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

/// One field change of an [`Op::Update`], applied in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    Title(String),
    Status(Status),
    Evidence(String),
    ClearEvidence,
    Blocker(String),
    ClearBlocker,
    TaskRef(TaskRef),
    ClearTaskRef,
}

/// An incremental operation, independent of any wire format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Add {
        title: String,
        status: Status,
        task_ref: Option<TaskRef>,
    },
    Update {
        id: ItemId,
        changes: Vec<Update>,
    },
    Reorder {
        ids: Vec<ItemId>,
    },
    /// Drop one row. Its id is never reused.
    Remove {
        id: ItemId,
    },
}

/// Supervisor result for a linked child. A failure leaves the row open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChildOutcome {
    Succeeded { evidence: String },
    Failed { reason: String },
}

/// Self-contained journal entry. `cursor` is monotonic from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub cursor: u64,
    pub revision: Revision,
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    Added(ChecklistItem),
    Updated(ChecklistItem),
    /// Full display order, ids only.
    Reordered(Vec<ItemId>),
    /// The row was removed. Its id stays retired.
    Removed(ItemId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    StaleRevision { expected: Revision, actual: Revision },
    UnknownItem(ItemId),
    DuplicateItem(ItemId),
    OrderLength { expected: usize, actual: usize },
    BadTransition { from: Status, to: Status },
    MissingEvidence,
    MissingBlocker,
    InvalidJournal { cursor: u64, reason: &'static str },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StaleRevision { expected, actual } => {
                write!(f, "stale revision: expected {expected:?}, actual {actual:?}")
            }
            Self::UnknownItem(id) => write!(f, "unknown item {id}"),
            Self::DuplicateItem(id) => write!(f, "duplicate item {id}"),
            Self::OrderLength { expected, actual } => {
                write!(f, "reorder needs {expected} ids, got {actual}")
            }
            Self::BadTransition { from, to } => write!(f, "cannot move {from} -> {to}"),
            Self::MissingEvidence => f.write_str("a done item needs evidence"),
            Self::MissingBlocker => f.write_str("a blocked item needs a reason"),
            Self::InvalidJournal { cursor, reason } => {
                write!(f, "invalid journal at {cursor}: {reason}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// In-memory session checklist. Restore it from its journal with [`Self::restore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checklist {
    revision: Revision,
    next_id: u32,
    items: Vec<ChecklistItem>,
    journal: Vec<Event>,
}

impl Default for Checklist {
    fn default() -> Self {
        Self {
            revision: Revision(0),
            next_id: 1,
            items: Vec::new(),
            journal: Vec::new(),
        }
    }
}

impl Checklist {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// Next id that [`Op::Add`] will assign. Ids are never reused, including after remove.
    pub fn next_id(&self) -> u32 {
        self.next_id
    }

    /// Next journal cursor to be written; also the count of emitted events.
    pub fn cursor(&self) -> u64 {
        self.journal.len() as u64
    }

    pub fn items(&self) -> &[ChecklistItem] {
        &self.items
    }

    pub fn journal(&self) -> &[Event] {
        &self.journal
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: ItemId) -> Option<&ChecklistItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Full list on demand, one compact row per line.
    pub fn render(&self) -> String {
        self.items
            .iter()
            .map(ChecklistItem::render)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Single-line status view: `tasks: 1✓ 2▶ 3· 4!`.
    pub fn summary(&self) -> String {
        let mut out = String::from("tasks:");
        for item in &self.items {
            out.push(' ');
            out.push_str(&item.id.to_string());
            out.push(item.status.glyph());
        }
        out
    }

    /// One-line `plan` tool result: `plan: 1✓ 2▶ 3· 4✗`.
    ///
    /// Blocked rows use `✗` here. [`Status::glyph`] stays `!` for the full task view.
    pub fn plan_line(&self) -> String {
        let mut out = String::from("plan:");
        for item in &self.items {
            out.push(' ');
            out.push_str(&item.id.to_string());
            out.push(plan_glyph(item.status));
        }
        out
    }

    /// Rebuild a list from a persisted projection. The journal starts empty; `revision`
    /// and retired ids are kept so later ops do not reuse them.
    pub fn from_persisted(revision: u64, next_id: u32, items: Vec<ChecklistItem>) -> Result<Self, Error> {
        let mut seen: Vec<ItemId> = Vec::with_capacity(items.len());
        let mut max_id = 0u32;
        for item in &items {
            if seen.contains(&item.id) {
                return Err(Error::DuplicateItem(item.id));
            }
            seen.push(item.id);
            max_id = max_id.max(item.id.0);
            persisted_ok(item)?;
        }
        let next_id = next_id.max(max_id.saturating_add(1)).max(1);
        Ok(Self {
            revision: Revision(revision),
            next_id,
            items,
            journal: Vec::new(),
        })
    }

    /// Only the requested rows, in the caller's order.
    pub fn items_for(&self, ids: &[ItemId]) -> Vec<ChecklistItem> {
        ids.iter().filter_map(|id| self.get(*id).cloned()).collect()
    }

    /// Current rows touched by events after `cursor`, in display order.
    pub fn changed_since(&self, cursor: u64) -> Vec<ChecklistItem> {
        let mut touched: Vec<ItemId> = Vec::new();
        for event in self.journal.iter().filter(|event| event.cursor > cursor) {
            match &event.kind {
                EventKind::Added(item) | EventKind::Updated(item) => touch(&mut touched, item.id),
                EventKind::Reordered(ids) => {
                    for id in ids {
                        touch(&mut touched, *id);
                    }
                }
                EventKind::Removed(_) => {}
            }
        }
        self.items
            .iter()
            .filter(|item| touched.contains(&item.id))
            .cloned()
            .collect()
    }

    /// Apply one op only if `expected` is the current revision.
    pub fn apply(&mut self, expected: Revision, op: Op) -> Result<Event, Error> {
        if expected != self.revision {
            return Err(Error::StaleRevision {
                expected,
                actual: self.revision,
            });
        }

        let kind = match op {
            Op::Add {
                title,
                status,
                task_ref,
            } => {
                let item = ChecklistItem {
                    id: ItemId(self.next_id),
                    title,
                    status,
                    evidence: None,
                    blocker: None,
                    task_ref,
                };
                validate(&item, Status::Pending)?;
                EventKind::Added(item)
            }
            Op::Update { id, changes } => {
                let mut item = self.get(id).ok_or(Error::UnknownItem(id))?.clone();
                let from = item.status;
                for change in changes {
                    apply_update(&mut item, change);
                }
                validate(&item, from)?;
                if from == Status::Blocked && item.status != Status::Blocked {
                    item.blocker = None;
                }
                EventKind::Updated(item)
            }
            Op::Reorder { ids } => {
                let order = reorder(self.items.clone(), &ids)?;
                self.items = order;
                EventKind::Reordered(ids)
            }
            Op::Remove { id } => {
                if self.get(id).is_none() {
                    return Err(Error::UnknownItem(id));
                }
                EventKind::Removed(id)
            }
        };

        if let EventKind::Added(item) = &kind {
            self.next_id = item.id.0.saturating_add(1);
        }
        // Commit only after every check passed.
        match &kind {
            EventKind::Added(item) => self.items.push(item.clone()),
            EventKind::Updated(item) => {
                let slot = self
                    .items
                    .iter_mut()
                    .find(|current| current.id == item.id)
                    .expect("validated item");
                *slot = item.clone();
            }
            EventKind::Reordered(_) => {}
            EventKind::Removed(id) => self.items.retain(|item| item.id != *id),
        }
        self.revision.0 += 1;
        let event = Event {
            cursor: self.cursor() + 1,
            revision: self.revision,
            kind,
        };
        self.journal.push(event.clone());
        Ok(event)
    }

    /// Add a pending row using the current revision.
    pub fn add(&mut self, title: impl Into<String>) -> Result<Event, Error> {
        let expected = self.revision;
        self.apply(
            expected,
            Op::Add {
                title: title.into(),
                status: Status::Pending,
                task_ref: None,
            },
        )
    }

    /// Update a row using the current revision.
    pub fn update(&mut self, id: ItemId, changes: Vec<Update>) -> Result<Event, Error> {
        let expected = self.revision;
        self.apply(expected, Op::Update { id, changes })
    }

    /// Replace the display order with `ids`, keeping item ids stable.
    pub fn reorder(&mut self, ids: Vec<ItemId>) -> Result<Event, Error> {
        let expected = self.revision;
        self.apply(expected, Op::Reorder { ids })
    }

    /// Remove a row using the current revision. The id stays retired.
    pub fn remove(&mut self, id: ItemId) -> Result<Event, Error> {
        let expected = self.revision;
        self.apply(expected, Op::Remove { id })
    }

    /// Link a child without granting any approval. Success verifies the row;
    /// failure keeps it open with the reason.
    pub fn link_child(
        &mut self,
        id: ItemId,
        task_ref: impl Into<TaskRef>,
        outcome: ChildOutcome,
    ) -> Result<Event, Error> {
        let mut changes = vec![Update::TaskRef(task_ref.into())];
        match outcome {
            ChildOutcome::Succeeded { evidence } => {
                changes.push(Update::Evidence(evidence));
                changes.push(Update::Status(Status::Done));
            }
            ChildOutcome::Failed { reason } => {
                changes.push(Update::Blocker(reason));
                changes.push(Update::Status(Status::Blocked));
            }
        }
        self.update(id, changes)
    }

    /// Rebuild list state from a journal (restart recovery), validating that
    /// cursors are contiguous, revisions advance by one and ops are coherent.
    pub fn restore(events: &[Event]) -> Result<Self, Error> {
        let mut out = Self::new();
        for (index, event) in events.iter().enumerate() {
            let expected_cursor = index as u64 + 1;
            if event.cursor != expected_cursor {
                return Err(Error::InvalidJournal {
                    cursor: event.cursor,
                    reason: "gap",
                });
            }
            // An event records the revision *after* its op.
            if event.revision.0 != out.revision.0 + 1 {
                return Err(Error::InvalidJournal {
                    cursor: event.cursor,
                    reason: "revision",
                });
            }
            match &event.kind {
                EventKind::Added(item) => {
                    if out.get(item.id).is_some() || item.id.0 < out.next_id {
                        return Err(Error::InvalidJournal {
                            cursor: event.cursor,
                            reason: "id",
                        });
                    }
                    out.items.push(item.clone());
                    out.next_id = item.id.0.saturating_add(1);
                }
                EventKind::Updated(item) => {
                    let slot =
                        out.items
                            .iter_mut()
                            .find(|current| current.id == item.id)
                            .ok_or(Error::InvalidJournal {
                                cursor: event.cursor,
                                reason: "unknown",
                            })?;
                    *slot = item.clone();
                }
                EventKind::Reordered(ids) => {
                    let items = std::mem::take(&mut out.items);
                    out.items = reorder(items, ids).map_err(|_| Error::InvalidJournal {
                        cursor: event.cursor,
                        reason: "order",
                    })?;
                }
                EventKind::Removed(id) => {
                    let pos = out
                        .items
                        .iter()
                        .position(|item| item.id == *id)
                        .ok_or(Error::InvalidJournal {
                            cursor: event.cursor,
                            reason: "unknown",
                        })?;
                    out.items.remove(pos);
                }
            }
            out.revision.0 += 1;
            out.journal.push(event.clone());
        }
        Ok(out)
    }
}

fn touch(ids: &mut Vec<ItemId>, id: ItemId) {
    if !ids.contains(&id) {
        ids.push(id);
    }
}

fn has_text(value: &Option<String>) -> bool {
    value.as_ref().is_some_and(|text| !text.is_empty())
}

fn persisted_ok(item: &ChecklistItem) -> Result<(), Error> {
    if item.status == Status::Done && !has_text(&item.evidence) {
        return Err(Error::MissingEvidence);
    }
    if item.status == Status::Blocked && !has_text(&item.blocker) {
        return Err(Error::MissingBlocker);
    }
    Ok(())
}

/// Glyph for the `plan` tool line. Blocked is `✗`; the task view keeps `!`.
fn plan_glyph(status: Status) -> char {
    match status {
        Status::Pending => '·',
        Status::InProgress => '▶',
        Status::Done => '✓',
        Status::Blocked => '✗',
    }
}

fn apply_update(item: &mut ChecklistItem, change: Update) {
    match change {
        Update::Title(value) => item.title = value,
        Update::Status(value) => item.status = value,
        Update::Evidence(value) => item.evidence = Some(value),
        Update::ClearEvidence => item.evidence = None,
        Update::Blocker(value) => item.blocker = Some(value),
        Update::ClearBlocker => item.blocker = None,
        Update::TaskRef(value) => item.task_ref = Some(value),
        Update::ClearTaskRef => item.task_ref = None,
    }
}

fn validate(item: &ChecklistItem, from: Status) -> Result<(), Error> {
    if !from.can_transition_to(item.status) {
        return Err(Error::BadTransition { from, to: item.status });
    }
    if item.status == Status::Done && !has_text(&item.evidence) {
        return Err(Error::MissingEvidence);
    }
    if item.status == Status::Blocked && !has_text(&item.blocker) {
        return Err(Error::MissingBlocker);
    }
    Ok(())
}

/// Validate a full-order id list and rebuild the rows in that order.
fn reorder(mut items: Vec<ChecklistItem>, ids: &[ItemId]) -> Result<Vec<ChecklistItem>, Error> {
    if items.len() != ids.len() {
        return Err(Error::OrderLength {
            expected: items.len(),
            actual: ids.len(),
        });
    }
    let mut seen: Vec<ItemId> = Vec::with_capacity(ids.len());
    for id in ids {
        if seen.contains(id) {
            return Err(Error::DuplicateItem(*id));
        }
        seen.push(*id);
    }
    for id in &seen {
        if !items.iter().any(|item| &item.id == id) {
            return Err(Error::UnknownItem(*id));
        }
    }
    let mut out = Vec::with_capacity(items.len());
    for id in ids {
        let pos = items.iter().position(|item| &item.id == id).expect("ids validated");
        out.push(items.remove(pos));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list_of_three() -> Checklist {
        let mut list = Checklist::new();
        list.add("parse ops").unwrap();
        list.add("apply").unwrap();
        list.add("preview").unwrap();
        list
    }

    #[test]
    fn add_assigns_stable_ids_and_compact_views() {
        let list = list_of_three();
        let ids: Vec<ItemId> = list.items().iter().map(|item| item.id).collect();
        assert_eq!(ids, vec![ItemId(1), ItemId(2), ItemId(3)]);
        assert_eq!(list.revision(), Revision(3));
        assert_eq!(list.cursor(), 3);
        assert_eq!(list.summary(), "tasks: 1· 2· 3·");
        assert_eq!(list.render(), "1· parse ops\n2· apply\n3· preview");
    }

    #[test]
    fn status_transitions_are_validated() {
        let mut list = list_of_three();
        let first = ItemId(1);

        list.update(
            first,
            vec![Update::Status(Status::InProgress), Update::Status(Status::Done)],
        )
        .unwrap_err(); // done needs evidence
        assert_eq!(list.get(first).unwrap().status, Status::Pending);

        list.update(first, vec![Update::Status(Status::InProgress)]).unwrap();
        list.update(
            first,
            vec![Update::Evidence("tests pass".into()), Update::Status(Status::Done)],
        )
        .unwrap();
        assert_eq!(list.get(first).unwrap().status, Status::Done);

        let reopened = list.update(first, vec![Update::Status(Status::InProgress)]);
        assert_eq!(
            reopened,
            Err(Error::BadTransition {
                from: Status::Done,
                to: Status::InProgress,
            })
        );

        let blocked = list.update(ItemId(2), vec![Update::Status(Status::Blocked)]);
        assert_eq!(blocked, Err(Error::MissingBlocker));
        list.update(
            ItemId(2),
            vec![
                Update::Blocker("needs base ref".into()),
                Update::Status(Status::Blocked),
            ],
        )
        .unwrap();
        assert_eq!(list.get(ItemId(2)).unwrap().status, Status::Blocked);

        // Leaving blocked drops the stale reason.
        list.update(ItemId(2), vec![Update::Status(Status::InProgress)])
            .unwrap();
        assert_eq!(list.get(ItemId(2)).unwrap().blocker, None);
    }

    #[test]
    fn stale_revision_is_rejected_without_mutation() {
        let mut server = list_of_three();
        let stale_client = server.clone();
        let base = server.revision();

        server.add("server row").unwrap();
        // The stale client submits its old expectation to the server.
        let wrong = server.apply(
            base,
            Op::Add {
                title: "stale row".into(),
                status: Status::Pending,
                task_ref: None,
            },
        );
        assert_eq!(
            wrong,
            Err(Error::StaleRevision {
                expected: base,
                actual: server.revision(),
            })
        );
        assert_eq!(stale_client.items(), list_of_three().items());
        assert_eq!(stale_client.revision(), base);

        // A client ahead of the server is stale too.
        let future = server.apply(Revision(99), Op::Reorder { ids: vec![] });
        assert!(matches!(future, Err(Error::StaleRevision { .. })));
        assert_eq!(server.len(), 4);
    }

    #[test]
    fn reorder_changes_order_not_ids() {
        let mut list = list_of_three();
        let before: Vec<ItemId> = list.items().iter().map(|item| item.id).collect();
        list.reorder(vec![ItemId(3), ItemId(1), ItemId(2)]).unwrap();
        let after: Vec<ItemId> = list.items().iter().map(|item| item.id).collect();
        assert_eq!(after, vec![ItemId(3), ItemId(1), ItemId(2)]);
        assert_eq!(before.len(), after.len());
        assert_eq!(list.render(), "3· preview\n1· parse ops\n2· apply");

        let revision = list.revision();
        assert_eq!(
            list.reorder(vec![ItemId(3), ItemId(3), ItemId(2)]),
            Err(Error::DuplicateItem(ItemId(3)))
        );
        assert_eq!(
            list.reorder(vec![ItemId(3), ItemId(1)]),
            Err(Error::OrderLength { expected: 3, actual: 2 })
        );
        assert_eq!(list.revision(), revision);
        assert_eq!(
            list.reorder(vec![ItemId(9), ItemId(1), ItemId(2)]),
            Err(Error::UnknownItem(ItemId(9)))
        );
    }

    #[test]
    fn events_are_compact_and_changed_rows_are_delta_only() {
        let mut list = list_of_three();
        let first_cursor = list.cursor();
        list.update(ItemId(2), vec![Update::Title("apply patch".into())])
            .unwrap();
        list.reorder(vec![ItemId(2), ItemId(1), ItemId(3)]).unwrap();

        let events: Vec<&Event> = list.journal().iter().skip(first_cursor as usize).collect();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].cursor, first_cursor + 1);
        assert_eq!(events[1].cursor, first_cursor + 2);
        assert_eq!(events[0].revision, Revision(first_cursor + 1));
        assert!(matches!(events[1].kind, EventKind::Reordered(_)));

        // Reorder touches order, not row content; changed rows are current snapshots.
        let changed = list.changed_since(first_cursor);
        let ids: Vec<ItemId> = changed.iter().map(|item| item.id).collect();
        assert_eq!(ids, vec![ItemId(2), ItemId(1), ItemId(3)]);
        assert_eq!(changed[0].title, "apply patch");
        assert!(list.changed_since(list.cursor()).is_empty());

        let requested = list.items_for(&[ItemId(3), ItemId(1)]);
        assert_eq!(requested.len(), 2);
        assert_eq!(requested[0].id, ItemId(3));
        assert_eq!(requested[1].id, ItemId(1));
    }

    #[test]
    fn restore_replays_journal_for_restart_recovery() {
        let mut list = list_of_three();
        list.update(
            ItemId(1),
            vec![Update::Evidence("ok".into()), Update::Status(Status::Done)],
        )
        .unwrap();
        list.reorder(vec![ItemId(3), ItemId(1), ItemId(2)]).unwrap();

        let restored = Checklist::restore(list.journal()).unwrap();
        assert_eq!(restored, list);
        assert_eq!(restored.summary(), list.summary());

        // A shorter journal restores exactly its prefix and can still accept ops.
        let mut partial = Checklist::restore(&list.journal()[..2]).unwrap();
        assert_eq!(partial.len(), 2);
        assert_eq!(partial.revision(), Revision(2));
        partial.add("after restart").unwrap();
        assert_eq!(partial.get(ItemId(3)).unwrap().title, "after restart");
    }

    #[test]
    fn restore_rejects_broken_journals() {
        let list = list_of_three();
        let event = list.journal()[1].clone();
        let gap = Event {
            cursor: event.cursor + 1,
            ..event.clone()
        };
        assert!(matches!(
            Checklist::restore(&[event, gap]),
            Err(Error::InvalidJournal { reason: "gap", .. })
        ));
        let wrong_revision = Event {
            revision: Revision(0),
            ..list.journal()[0].clone()
        };
        assert!(matches!(
            Checklist::restore(&[wrong_revision]),
            Err(Error::InvalidJournal { reason: "revision", .. })
        ));
    }

    #[test]
    fn linking_a_completed_child_verifies_without_git_approval() {
        let mut list = list_of_three();
        let succeeded = list
            .link_child(
                ItemId(1),
                "child-1",
                ChildOutcome::Succeeded {
                    evidence: "tests pass".into(),
                },
            )
            .unwrap();
        let item = list.get(ItemId(1)).unwrap();
        assert_eq!(item.status, Status::Done);
        assert_eq!(item.evidence.as_deref(), Some("tests pass"));
        assert_eq!(item.task_ref.as_ref().unwrap().as_str(), "child-1");
        // Exactly one status change: no approval event or field is introduced.
        assert!(matches!(succeeded.kind, EventKind::Updated(_)));
        assert_eq!(list.journal().len(), 4);
        let debug = format!("{item:?}");
        assert!(!debug.contains("git"));
        assert!(!debug.contains("approv"));

        let failed = list
            .link_child(
                ItemId(2),
                "child-2",
                ChildOutcome::Failed {
                    reason: "quota exhausted".into(),
                },
            )
            .unwrap();
        let failed_item = list.get(ItemId(2)).unwrap();
        assert_eq!(failed_item.status, Status::Blocked);
        assert_eq!(failed_item.blocker.as_deref(), Some("quota exhausted"));
        assert_eq!(failed_item.task_ref.as_ref().unwrap().as_str(), "child-2");
        assert!(matches!(failed.kind, EventKind::Updated(_)));
    }

    #[test]
    fn remove_drops_the_row_and_does_not_reuse_its_id() {
        let mut list = list_of_three();
        let revision = list.revision();
        assert_eq!(list.remove(ItemId(9)), Err(Error::UnknownItem(ItemId(9))));
        assert_eq!(list.revision(), revision);

        list.remove(ItemId(2)).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.get(ItemId(2)).is_none());
        assert_eq!(list.next_id(), 4);
        list.add("after").unwrap();
        assert_eq!(list.get(ItemId(4)).unwrap().title, "after");
        assert_eq!(list.plan_line(), "plan: 1· 3· 4·");

        let restored = Checklist::restore(list.journal()).unwrap();
        assert_eq!(restored, list);
    }

    #[test]
    fn plan_line_marks_blocked_with_a_cross() {
        let mut list = list_of_three();
        list.update(ItemId(1), vec![Update::Status(Status::InProgress)])
            .unwrap();
        list.update(
            ItemId(2),
            vec![Update::Evidence("ok".into()), Update::Status(Status::Done)],
        )
        .unwrap();
        list.update(
            ItemId(3),
            vec![Update::Blocker("no base".into()), Update::Status(Status::Blocked)],
        )
        .unwrap();
        assert_eq!(list.plan_line(), "plan: 1▶ 2✓ 3✗");
        assert_eq!(list.summary(), "tasks: 1▶ 2✓ 3!");
    }

    #[test]
    fn from_persisted_keeps_revision_and_retired_ids() {
        let mut list = list_of_three();
        list.remove(ItemId(2)).unwrap();
        list.update(
            ItemId(3),
            vec![Update::Blocker("stuck".into()), Update::Status(Status::Blocked)],
        )
        .unwrap();
        let restored = Checklist::from_persisted(list.revision().0, list.next_id(), list.items().to_vec()).unwrap();
        assert_eq!(restored.revision(), list.revision());
        assert_eq!(restored.next_id(), list.next_id());
        assert_eq!(restored.items(), list.items());
        assert!(restored.journal().is_empty());
        restored.clone().add("next").unwrap();
        assert_eq!(
            Checklist::from_persisted(1, 1, list.items().to_vec())
                .unwrap()
                .next_id(),
            list.next_id()
        );
        let mut dup = list.items().to_vec();
        dup.push(dup[0].clone());
        assert_eq!(
            Checklist::from_persisted(1, 4, dup),
            Err(Error::DuplicateItem(ItemId(1)))
        );
    }
}
