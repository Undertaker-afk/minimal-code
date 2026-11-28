//! Filter, order, and keyset cursor. The sort key is `seq` only, so a page stays stable
//! when a later row is inserted.

use crate::error::{Error, Result};
use crate::id::{AttemptId, Seq, SessionId, TaskId};
use crate::record::{Phase, RecordKind, Role};

/// Inclusive page size. `101` is rejected; `100` is a full page.
pub const PAGE_MAX: u32 = 100;
/// Smallest accepted page size.
pub const PAGE_MIN: u32 = 1;
/// Limit used by [`Query::new`] and [`TaskQuery::new`].
pub const DEFAULT_PAGE: u32 = 50;

/// `ORDER BY seq ASC` or `ORDER BY seq DESC`. No other order is part of the contract.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Order {
    SeqAsc,
    SeqDesc,
}

impl Order {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SeqAsc => "asc",
            Self::SeqDesc => "desc",
        }
    }

    pub const ALL: [Order; 2] = [Self::SeqAsc, Self::SeqDesc];
}

/// History-row query. `session_id` is required. An empty filter list matches nothing;
/// `None` matches every value of that column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub session_id: SessionId,
    pub task_id: Option<TaskId>,
    pub attempt_id: Option<AttemptId>,
    pub phases: Option<Vec<Phase>>,
    pub kinds: Option<Vec<RecordKind>>,
    pub roles: Option<Vec<Role>>,
    pub order: Order,
    /// Exclusive bound. Ascending pages keep `seq` greater than this; descending pages keep `seq` less than this.
    pub after: Option<Seq>,
    pub limit: u32,
}

impl Query {
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id,
            task_id: None,
            attempt_id: None,
            phases: None,
            kinds: None,
            roles: None,
            order: Order::SeqAsc,
            after: None,
            limit: DEFAULT_PAGE,
        }
    }
}

/// Latest row of each task (`MAX(seq)` per `task_id`), then the same keyset on that `seq`.
/// Phase and role filters apply to the latest row, not to earlier rows of the task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskQuery {
    pub session_id: SessionId,
    pub phases: Option<Vec<Phase>>,
    pub roles: Option<Vec<Role>>,
    pub order: Order,
    pub after: Option<Seq>,
    pub limit: u32,
}

impl TaskQuery {
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id,
            phases: None,
            roles: None,
            order: Order::SeqDesc,
            after: None,
            limit: DEFAULT_PAGE,
        }
    }
}

/// Validate that `limit` is within `1..=100`.
pub fn check_limit(limit: u32) -> Result<()> {
    if (PAGE_MIN..=PAGE_MAX).contains(&limit) {
        Ok(())
    } else {
        Err(Error::PageLimit {
            max: PAGE_MAX,
            got: limit,
        })
    }
}
