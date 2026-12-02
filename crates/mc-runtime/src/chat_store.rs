//! Durable SQLite store for chat metadata and append-only transcripts (PLAN §22.1.2, §23.3).

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use mc_agent::Entry;
use mc_db::{
    Database, DbError, Migration, SchemaModule, history,
    rusqlite::{self, OptionalExtension, Row, types::ToSqlOutput},
};
use mc_tokens::Usage;
use thiserror::Error;

use crate::{
    session::{INTERRUPTED_BY_RESTART, Mode, RunId},
    snapshot::{
        QueueId, QueuedPrompt, RunRecord, RunState, SNAPSHOT_VERSION, SessionSnapshot, SessionSnapshotStore,
        SnapshotError, TitleWrite, TranscriptRecord,
    },
};

/// Schema owner name in `mc_migrations` (`chats`).
pub const CHATS_SCHEMA_OWNER: &str = "chats";

/// Maximum page size for chat and transcript listings.
pub const CHAT_PAGE_MAX: u32 = 100;
/// Default page size for chat and transcript listings.
pub const CHAT_DEFAULT_PAGE: u32 = 50;

const V1: &str = "
CREATE TABLE chats (
    chat_id            TEXT    PRIMARY KEY,
    workspace          TEXT,
    title              TEXT    NOT NULL,
    model              TEXT    NOT NULL,
    mode               TEXT    NOT NULL DEFAULT 'build' CHECK (mode IN ('build', 'plan')),
    archived           INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    created_at_ms      INTEGER NOT NULL CHECK (created_at_ms >= 0),
    updated_at_ms      INTEGER NOT NULL CHECK (updated_at_ms >= 0),
    revision           INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0),
    turns              INTEGER NOT NULL DEFAULT 0 CHECK (turns >= 0),
    last_run           INTEGER NOT NULL DEFAULT 0 CHECK (last_run >= 0),
    usage_input        INTEGER NOT NULL DEFAULT 0 CHECK (usage_input >= 0),
    usage_cache_write  INTEGER NOT NULL DEFAULT 0 CHECK (usage_cache_write >= 0),
    usage_cache_read   INTEGER NOT NULL DEFAULT 0 CHECK (usage_cache_read >= 0),
    usage_output       INTEGER NOT NULL DEFAULT 0 CHECK (usage_output >= 0),
    usage_reasoning    INTEGER NOT NULL DEFAULT 0 CHECK (usage_reasoning >= 0),
    usd                REAL    NOT NULL DEFAULT 0.0 CHECK (usd >= 0.0),
    queue_held         INTEGER NOT NULL DEFAULT 0 CHECK (queue_held IN (0, 1)),
    next_queue_id      INTEGER NOT NULL DEFAULT 1 CHECK (next_queue_id >= 0),
    runs_json          TEXT    NOT NULL DEFAULT '[]',
    queue_json         TEXT    NOT NULL DEFAULT '[]'
) WITHOUT ROWID;

CREATE INDEX chats_by_workspace_recency
    ON chats (workspace, archived, updated_at_ms DESC, chat_id DESC);

CREATE INDEX chats_by_recency
    ON chats (archived, updated_at_ms DESC, chat_id DESC);

CREATE TABLE chats_transcript (
    chat_id       TEXT    NOT NULL REFERENCES chats(chat_id) ON DELETE CASCADE,
    seq           INTEGER NOT NULL CHECK (seq >= 0),
    run_id        INTEGER NOT NULL CHECK (run_id >= 0),
    turn          INTEGER NOT NULL CHECK (turn >= 0),
    entry_kind    TEXT    NOT NULL CHECK (length(entry_kind) > 0),
    payload_json  TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL CHECK (created_at_ms >= 0),
    PRIMARY KEY (chat_id, seq)
) WITHOUT ROWID;

CREATE INDEX chats_transcript_run_turn
    ON chats_transcript (chat_id, run_id, turn, seq);

CREATE TRIGGER chats_transcript_immutable BEFORE UPDATE ON chats_transcript
BEGIN
    SELECT RAISE(ABORT, 'chats_transcript rows are append-only');
END;
";

/// FTS5 index of chat titles and user/assistant transcript text (PLAN.md §21.8, §21.9). Tool output is
/// deliberately excluded: `chats_transcript_search` only projects the `user`, `user_blocks` and `assistant`
/// entry kinds, and `body` is built from their text blocks, never from tool results. Triggers keep the index
/// in sync with appends, title changes and deletes; the statements at the end backfill an existing version-1
/// database during the migration.
const V2_FTS: &str = "
CREATE VIRTUAL TABLE chats_fts USING fts5(
    chat_id UNINDEXED,
    seq     UNINDEXED,
    title,
    body,
    tokenize = 'unicode61'
);

CREATE VIEW chats_transcript_search AS
SELECT c.chat_id AS chat_id,
       c.seq      AS seq,
       COALESCE((
           SELECT group_concat(part, ' ')
           FROM (
               SELECT json_extract(c.payload_json, '$.user') AS part
               WHERE c.entry_kind = 'user'
               UNION ALL
               SELECT json_extract(block.value, '$.content') AS part
               FROM json_each(json_extract(c.payload_json, '$.user_blocks')) AS block
               WHERE c.entry_kind = 'user_blocks'
                 AND json_extract(block.value, '$.type') = 'text'
               UNION ALL
               SELECT json_extract(block.value, '$.text') AS part
               FROM json_each(json_extract(c.payload_json, '$.assistant')) AS block
               WHERE c.entry_kind = 'assistant'
                 AND json_extract(block.value, '$.text') IS NOT NULL
           )
           WHERE part IS NOT NULL AND part <> ''
       ), '') AS body
FROM chats_transcript AS c
WHERE c.entry_kind IN ('user', 'user_blocks', 'assistant');

CREATE TRIGGER chats_fts_chats_ai AFTER INSERT ON chats BEGIN
    INSERT INTO chats_fts (chat_id, seq, title, body) VALUES (new.chat_id, -1, new.title, '');
END;

CREATE TRIGGER chats_fts_chats_au_title AFTER UPDATE OF title ON chats BEGIN
    DELETE FROM chats_fts WHERE chat_id = old.chat_id AND seq = -1;
    INSERT INTO chats_fts (chat_id, seq, title, body) VALUES (new.chat_id, -1, new.title, '');
END;

CREATE TRIGGER chats_fts_chats_ad AFTER DELETE ON chats BEGIN
    DELETE FROM chats_fts WHERE chat_id = old.chat_id;
END;

CREATE TRIGGER chats_fts_transcript_ai AFTER INSERT ON chats_transcript
WHEN new.entry_kind IN ('user', 'user_blocks', 'assistant') BEGIN
    INSERT INTO chats_fts (chat_id, seq, title, body)
    SELECT s.chat_id, s.seq, '', s.body
    FROM chats_transcript_search AS s
    WHERE s.chat_id = new.chat_id AND s.seq = new.seq;
END;

CREATE TRIGGER chats_fts_transcript_ad AFTER DELETE ON chats_transcript BEGIN
    DELETE FROM chats_fts WHERE chat_id = old.chat_id AND seq = old.seq;
END;

INSERT INTO chats_fts (chat_id, seq, title, body)
SELECT chat_id, -1, title, '' FROM chats;

INSERT INTO chats_fts (chat_id, seq, title, body)
SELECT chat_id, seq, '', body FROM chats_transcript_search;
";

/// Session checklist (wave 6 B6). `checklist_json` holds the serialized `ChecklistSnapshot`, empty string for
/// "no checklist" (every pre-v3 row); `checklist_revision` mirrors its revision for cheap inspection.
const V3_CHECKLIST: &str = "
ALTER TABLE chats ADD COLUMN checklist_json TEXT NOT NULL DEFAULT '';
ALTER TABLE chats ADD COLUMN checklist_revision INTEGER NOT NULL DEFAULT 0 CHECK (checklist_revision >= 0);
";

/// Uncommitted-change log of the session (frontend request 5): JSON array of [`crate::ChangeRecord`].
/// Separate from the checklist migration; the orchestrator renumbers on merge.
const CHANGES_JSON_MIGRATION: &str = "
ALTER TABLE chats ADD COLUMN changes_json TEXT NOT NULL DEFAULT '[]';
";

/// Per-chat status for the sidebar (frontend request 6), derived from the last run of the saved snapshot. The
/// backfill mirrors [`ChatStatus::from_runs`] for chats saved before this column. Kept apart from the checklist
/// and change-log migrations; the orchestrator renumbers on merge.
const STATUS_MIGRATION: &str = "
ALTER TABLE chats ADD COLUMN status TEXT NOT NULL DEFAULT 'idle'
    CHECK (status IN ('idle', 'running', 'awaiting_approval', 'awaiting_input', 'failed', 'interrupted'));

UPDATE chats SET status = CASE json_extract(runs_json, '$[#-1].state')
    WHEN 'running' THEN 'running'
    WHEN 'cancelling' THEN 'running'
    WHEN 'awaiting_approval' THEN 'awaiting_approval'
    WHEN 'awaiting_input' THEN 'awaiting_input'
    WHEN 'cancelled' THEN 'interrupted'
    WHEN 'failed' THEN CASE
        WHEN json_extract(runs_json, '$[#-1].detail') = 'interrupted: the session closed before the run finished'
            THEN 'interrupted'
        ELSE 'failed' END
    ELSE 'idle' END;
";

/// Questions and approvals open at save time ([`crate::PendingPrompt`]), so they come back on resume.
const PENDING_PROMPTS_MIGRATION: &str = "
ALTER TABLE chats ADD COLUMN pending_prompts_json TEXT NOT NULL DEFAULT '[]';
";

/// Tombstones for deleted chats (frontend request 7): a snapshot saved after `delete` must not bring the chat back.
/// Kept apart from the checklist, change-log and status migrations; the orchestrator renumbers on merge.
const DELETED_CHATS_MIGRATION: &str = "
CREATE TABLE chats_deleted (
    chat_id       TEXT    PRIMARY KEY,
    deleted_at_ms INTEGER NOT NULL CHECK (deleted_at_ms >= 0)
) WITHOUT ROWID;
";

/// Whether the title was set by the user (`rename`) rather than generated (frontend request 8). An automatic title
/// never overwrites a user title. Kept apart from the other chats migrations; the orchestrator renumbers on merge.
const TITLE_IS_USER_MIGRATION: &str = "
ALTER TABLE chats ADD COLUMN title_is_user INTEGER NOT NULL DEFAULT 0 CHECK (title_is_user IN (0, 1));
";

/// The goal-mode status ([`crate::GoalStatus`], JSON; empty when the chat never had a goal). Kept apart from the
/// other chats migrations; the orchestrator renumbers on merge.
const GOAL_JSON_MIGRATION: &str = "
ALTER TABLE chats ADD COLUMN goal_json TEXT NOT NULL DEFAULT '';
";

/// Subagent task history and implement-task results ([`crate::TaskSnapshot`]), so finished tasks survive resume.
const TASKS_MIGRATION: &str = "
ALTER TABLE chats ADD COLUMN tasks_json TEXT NOT NULL DEFAULT '[]';
";

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "create_chats_and_transcript",
        sql: V1,
    },
    Migration {
        version: 2,
        name: "fts_chats_title_and_transcript",
        sql: V2_FTS,
    },
    Migration {
        version: 3,
        name: "chat_checklist",
        sql: V3_CHECKLIST,
    },
    Migration {
        version: 4,
        name: "chats_changes_json",
        sql: CHANGES_JSON_MIGRATION,
    },
    Migration {
        version: 5,
        name: "chats_status",
        sql: STATUS_MIGRATION,
    },
    Migration {
        version: 6,
        name: "chats_deleted_tombstones",
        sql: DELETED_CHATS_MIGRATION,
    },
    Migration {
        version: 7,
        name: "chats_title_is_user",
        sql: TITLE_IS_USER_MIGRATION,
    },
    Migration {
        version: 8,
        name: "chats_pending_prompts",
        sql: PENDING_PROMPTS_MIGRATION,
    },
    Migration {
        version: 9,
        name: "chats_goal_json",
        sql: GOAL_JSON_MIGRATION,
    },
    Migration {
        version: 10,
        name: "chats_tasks",
        sql: TASKS_MIGRATION,
    },
];

/// Schema module for the `chats` owner. Pass alongside `mc_db::history::MODULE` when opening `minimal.db`.
pub const CHATS_MODULE: SchemaModule = SchemaModule::new(CHATS_SCHEMA_OWNER, MIGRATIONS);

/// Opens `minimal.db` at `path` with both `history` and `chats` schema modules migrated.
pub fn open_minimal_db(path: impl AsRef<Path>) -> Result<Arc<Mutex<Database>>, DbError> {
    let db = Database::open(path, &[history::MODULE, CHATS_MODULE])?;
    Ok(Arc::new(Mutex::new(db)))
}

/// Errors returned by [`SqliteChatStore`].
#[derive(Debug, Error)]
pub enum ChatStoreError {
    #[error(transparent)]
    Db(#[from] DbError),

    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),

    #[error("invalid {field}: {reason}")]
    InvalidField { field: &'static str, reason: &'static str },

    #[error("page limit {got} is outside 1..={max}")]
    PageLimit { max: u32, got: u32 },

    #[error("chat `{0}` not found")]
    NotFound(String),

    #[error("chat `{0}` already exists")]
    AlreadyExists(String),

    /// The id was deleted earlier; a deleted id is never reused.
    #[error("chat `{0}` was deleted")]
    Deleted(String),

    #[error("corrupt or incompatible persisted data: {0}")]
    Corrupt(String),
}

/// What a sidebar row shows for a chat without opening it. Derived from the last run in the saved snapshot.
///
/// The value is as of the last snapshot save. A live session's current state is `ChatView::run_state`; a save
/// is not triggered by every approval or question, so a chat can read `Running` here while it waits for the user.
/// A chat with no live session that still reads `Running` or `Awaiting*` lost its process mid-run:
/// [`at_rest`](Self::at_rest) turns that into [`Interrupted`](Self::Interrupted).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChatStatus {
    /// No run, or the last run finished normally.
    Idle,
    /// A run was in flight (or cancelling).
    Running,
    /// The run was blocked on a `run` command approval.
    AwaitingApproval,
    /// The run was blocked on an `ask` question.
    AwaitingInput,
    /// The last run failed (budget, refusal, provider error, guard).
    Failed,
    /// The user cancelled the last run, or the process stopped before it finished.
    Interrupted,
}

impl ChatStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::AwaitingApproval => "awaiting_approval",
            Self::AwaitingInput => "awaiting_input",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "idle" => Self::Idle,
            "running" => Self::Running,
            "awaiting_approval" => Self::AwaitingApproval,
            "awaiting_input" => Self::AwaitingInput,
            "failed" => Self::Failed,
            "interrupted" => Self::Interrupted,
            _ => return None,
        })
    }

    /// Status of a snapshot with these runs: decided by the last run only.
    pub fn from_runs(runs: &[RunRecord]) -> Self {
        let Some(last) = runs.last() else {
            return Self::Idle;
        };
        match last.state {
            RunState::Running | RunState::Cancelling => Self::Running,
            RunState::AwaitingApproval => Self::AwaitingApproval,
            RunState::AwaitingInput => Self::AwaitingInput,
            RunState::Finished => Self::Idle,
            RunState::Cancelled => Self::Interrupted,
            RunState::Failed if last.detail.as_deref() == Some(INTERRUPTED_BY_RESTART) => Self::Interrupted,
            RunState::Failed => Self::Failed,
        }
    }

    /// The status to show for a chat that has no live session: a run that was still going when the process
    /// stopped can not be going now.
    pub fn at_rest(self) -> Self {
        match self {
            Self::Running | Self::AwaitingApproval | Self::AwaitingInput => Self::Interrupted,
            other => other,
        }
    }
}

/// Metadata for one persisted chat.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatRecord {
    pub chat_id: String,
    pub workspace: Option<PathBuf>,
    pub title: String,
    pub model: String,
    pub mode: Mode,
    pub archived: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub turns: u32,
    pub last_run: RunId,
    pub usage: Usage,
    pub usd: f64,
    /// See [`ChatStatus`]. Chats saved before the status migration are backfilled from their last run.
    pub status: ChatStatus,
}

/// Parameters for creating a new chat row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewChat {
    pub chat_id: String,
    pub workspace: Option<PathBuf>,
    pub title: String,
    pub model: String,
    pub mode: Mode,
    /// Optional explicit creation timestamp in Unix milliseconds (`None` = current clock).
    pub created_at_ms: Option<u64>,
}

impl NewChat {
    pub fn new(chat_id: impl Into<String>, title: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            chat_id: chat_id.into(),
            workspace: None,
            title: title.into(),
            model: model.into(),
            mode: Mode::Build,
            created_at_ms: None,
        }
    }
}

/// Filter for the chat's workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WorkspaceFilter {
    #[default]
    All,
    Exact(PathBuf),
    Unfiled,
}

/// Filter for archived vs active chats.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ArchiveFilter {
    #[default]
    ActiveOnly,
    ArchivedOnly,
    All,
}

/// Keyset cursor for listing chats ordered by recency (`updated_at_ms DESC, chat_id DESC`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatCursor {
    pub updated_at_ms: u64,
    pub chat_id: String,
}

/// Query parameters for listing chats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatListQuery {
    pub workspace: WorkspaceFilter,
    pub archived: ArchiveFilter,
    pub after: Option<ChatCursor>,
    pub limit: u32,
}

impl Default for ChatListQuery {
    fn default() -> Self {
        Self {
            workspace: WorkspaceFilter::All,
            archived: ArchiveFilter::ActiveOnly,
            after: None,
            limit: CHAT_DEFAULT_PAGE,
        }
    }
}

/// One page of [`ChatRecord`]s ordered by recency (`updated_at_ms DESC, chat_id DESC`).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatPage {
    pub chats: Vec<ChatRecord>,
    pub applied_limit: u32,
    pub next_cursor: Option<ChatCursor>,
}

/// Query for [`SqliteChatStore::search`]. `text` is a plain phrase, not FTS5 syntax: operators, quotes and
/// punctuation are escaped before it reaches `MATCH`. `workspace = None` searches every workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSearchQuery {
    pub text: String,
    pub workspace: Option<PathBuf>,
    pub limit: u32,
    /// Include archived chats. Off by default, like [`ChatListQuery`].
    pub include_archived: bool,
}

impl Default for ChatSearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            workspace: None,
            limit: CHAT_DEFAULT_PAGE,
            include_archived: false,
        }
    }
}

/// One FTS5 hit. A hit is either a chat title (`seq = None`) or one user/assistant transcript entry.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSearchHit {
    pub chat_id: String,
    pub title: String,
    /// Plain text around the match; markers are empty, matches are separated by `…`.
    pub snippet: String,
    /// SQLite FTS5 `bm25` score: lower (more negative) means more relevant.
    pub rank: f64,
    /// Sequence of the matching transcript entry; `None` for a title match.
    pub seq: Option<u64>,
}

/// One raw stored row from `chats_transcript`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptRow {
    pub chat_id: String,
    pub seq: u64,
    pub run_id: RunId,
    pub turn: u32,
    pub entry_kind: String,
    pub payload_json: String,
    pub created_at_ms: u64,
}

/// Keyset-paged transcript rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptRowPage {
    pub rows: Vec<TranscriptRow>,
    pub applied_limit: u32,
    pub next_seq: Option<u64>,
}

/// Typed keyset-paged transcript entries.
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptPage {
    pub records: Vec<TranscriptRecord>,
    pub applied_limit: u32,
    pub next_seq: Option<u64>,
}

/// Both chat metadata and the full resumable session snapshot returned by [`SqliteChatStore::reopen`].
#[derive(Clone, Debug, PartialEq)]
pub struct ReopenedChat {
    pub chat: ChatRecord,
    pub snapshot: SessionSnapshot,
}

const CHAT_COLUMNS: &str = "chat_id, workspace, title, model, mode, archived, \
    created_at_ms, updated_at_ms, turns, last_run, \
    usage_input, usage_cache_write, usage_cache_read, usage_output, usage_reasoning, usd, status";

/// SQLite persistence for chat metadata and append-only transcripts.
#[derive(Clone, Debug)]
pub struct SqliteChatStore {
    db: Arc<Mutex<Database>>,
}

impl SqliteChatStore {
    /// Opens (or creates) `minimal.db` at `path` with [`CHATS_MODULE`] migrated.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ChatStoreError> {
        let db = Database::open(path, &[CHATS_MODULE])?;
        Ok(Self::from_database(Arc::new(Mutex::new(db))))
    }

    /// Opens an in-memory database with [`CHATS_MODULE`] migrated, for tests.
    pub fn open_in_memory() -> Result<Self, ChatStoreError> {
        let db = Database::open_in_memory(&[CHATS_MODULE])?;
        Ok(Self::from_database(Arc::new(Mutex::new(db))))
    }

    /// Wraps an already-opened [`Database`] handle (which must include [`CHATS_MODULE`]).
    pub fn from_database(db: Arc<Mutex<Database>>) -> Self {
        Self { db }
    }

    /// Returns the underlying shared database handle.
    pub fn database(&self) -> &Arc<Mutex<Database>> {
        &self.db
    }

    fn lock(&self) -> MutexGuard<'_, Database> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Creates a new chat metadata row. Fails with [`ChatStoreError::AlreadyExists`] if `chat_id` is taken and with
    /// [`ChatStoreError::Deleted`] if it was deleted earlier.
    pub fn create(&self, new_chat: NewChat) -> Result<ChatRecord, ChatStoreError> {
        let chat_id = validate_id(&new_chat.chat_id)?;
        let workspace = validate_workspace(new_chat.workspace.as_deref())?;
        let title = validate_title(&new_chat.title)?;
        let model = validate_model(&new_chat.model)?;
        let ts = match new_chat.created_at_ms {
            Some(ms) => validate_timestamp(ms, "created_at_ms")?,
            None => now_ms(),
        };

        let mut db = self.lock();
        db.transaction(|tx| -> Result<ChatRecord, ChatStoreError> {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM chats WHERE chat_id = ?1)",
                [&chat_id],
                |r| r.get(0),
            )?;
            if exists {
                return Err(ChatStoreError::AlreadyExists(chat_id));
            }
            if is_deleted(tx, &chat_id)? {
                return Err(ChatStoreError::Deleted(chat_id));
            }
            tx.execute(
                "INSERT INTO chats (
                    chat_id, workspace, title, model, mode, archived, created_at_ms, updated_at_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6)",
                rusqlite::params![chat_id, workspace, title, model, mode_str(new_chat.mode), ts as i64],
            )?;
            select_chat(tx, &chat_id)?.ok_or_else(|| ChatStoreError::NotFound(chat_id))
        })
    }

    /// Reads one chat's metadata, or `Ok(None)` if absent.
    pub fn get(&self, chat_id: &str) -> Result<Option<ChatRecord>, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let db = self.lock();
        select_chat(db.connection(), &chat_id)
    }

    /// Lists chats filtered by workspace and archive state, ordered by recency (`updated_at_ms DESC, chat_id DESC`).
    pub fn list(&self, query: &ChatListQuery) -> Result<ChatPage, ChatStoreError> {
        check_page_limit(query.limit)?;
        let mut sql = format!("SELECT {CHAT_COLUMNS} FROM chats WHERE 1 = 1");
        let mut params: Vec<rusqlite::types::Value> = Vec::new();

        match &query.workspace {
            WorkspaceFilter::All => {}
            WorkspaceFilter::Exact(path) => {
                let ws = validate_workspace(Some(path.as_path()))?.expect("Some path produces Some string");
                sql.push_str(" AND workspace = ?");
                params.push(ws.into());
            }
            WorkspaceFilter::Unfiled => {
                sql.push_str(" AND workspace IS NULL");
            }
        }

        match query.archived {
            ArchiveFilter::ActiveOnly => sql.push_str(" AND archived = 0"),
            ArchiveFilter::ArchivedOnly => sql.push_str(" AND archived = 1"),
            ArchiveFilter::All => {}
        }

        if let Some(after) = &query.after {
            let after_id = validate_id(&after.chat_id)?;
            let after_ts = validate_timestamp(after.updated_at_ms, "updated_at_ms")?;
            sql.push_str(" AND (updated_at_ms < ? OR (updated_at_ms = ? AND chat_id < ?))");
            params.push((after_ts as i64).into());
            params.push((after_ts as i64).into());
            params.push(after_id.into());
        }

        sql.push_str(" ORDER BY updated_at_ms DESC, chat_id DESC LIMIT ?");
        params.push((i64::from(query.limit) + 1).into());

        let db = self.lock();
        let mut stmt = db.connection().prepare(&sql)?;
        let mut chats = stmt
            .query_map(
                rusqlite::params_from_iter(params.iter().map(ToSqlOutput::from)),
                row_to_chat,
            )?
            .collect::<Result<Vec<_>, _>>()?;

        let more = chats.len() > query.limit as usize;
        chats.truncate(query.limit as usize);
        let next_cursor = if more {
            chats.last().map(|c| ChatCursor {
                updated_at_ms: c.updated_at_ms,
                chat_id: c.chat_id.clone(),
            })
        } else {
            None
        };

        Ok(ChatPage {
            chats,
            applied_limit: query.limit,
            next_cursor,
        })
    }

    /// Full-text search over chat titles and user/assistant transcript text, ordered by relevance
    /// ([`ChatSearchHit::rank`], ascending). Archived chats are excluded unless `include_archived` is set.
    /// An empty query (or one with no indexable terms) returns no hits rather than an FTS5 syntax error.
    pub fn search(&self, query: &ChatSearchQuery) -> Result<Vec<ChatSearchHit>, ChatStoreError> {
        check_page_limit(query.limit)?;
        let match_expr = fts_match_expr(&query.text);
        if match_expr.is_empty() {
            return Ok(Vec::new());
        }
        let workspace = query
            .workspace
            .as_deref()
            .map(|path| validate_workspace(Some(path)))
            .transpose()?
            .flatten();

        let db = self.lock();
        let mut stmt = db.connection().prepare(
            "SELECT chats_fts.chat_id, c.title,
                    snippet(chats_fts, -1, '', '', '…', 12) AS snippet,
                    bm25(chats_fts) AS rank,
                    chats_fts.seq
             FROM chats_fts
             JOIN chats AS c ON c.chat_id = chats_fts.chat_id
             WHERE chats_fts MATCH ?1
               AND (?2 IS NULL OR c.workspace = ?2)
               AND (?3 OR c.archived = 0)
             ORDER BY rank ASC, chats_fts.chat_id ASC, chats_fts.seq ASC
             LIMIT ?4",
        )?;
        let hits = stmt
            .query_map(
                rusqlite::params![match_expr, workspace, query.include_archived, i64::from(query.limit)],
                |r| {
                    let seq_raw: i64 = r.get(4)?;
                    Ok(ChatSearchHit {
                        chat_id: r.get(0)?,
                        title: r.get(1)?,
                        snippet: r.get(2)?,
                        rank: r.get(3)?,
                        seq: u64::try_from(seq_raw).ok(),
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(hits)
    }

    /// Renames a chat and refreshes `updated_at_ms`. The title now counts as the user's: a later automatic title
    /// from [`set_auto_title`](Self::set_auto_title) (the session's `ChatTitled`) does not overwrite it.
    pub fn rename(&self, chat_id: &str, title: &str) -> Result<ChatRecord, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let title = validate_title(title)?;
        self.update_chat(&chat_id, |tx, now| {
            tx.execute(
                "UPDATE chats SET title = ?2, title_is_user = 1, updated_at_ms = ?3 WHERE chat_id = ?1",
                rusqlite::params![chat_id, title, now as i64],
            )
        })
    }

    /// Stores an automatic title unless the user renamed the chat. Does not touch `updated_at_ms`, so the sidebar
    /// order does not jump when a title arrives. [`TitleWrite::NotStored`] means there is no such chat.
    pub fn set_auto_title(&self, chat_id: &str, title: &str) -> Result<TitleWrite, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let title = validate_title(title)?;
        let mut db = self.lock();
        db.transaction(|tx| -> Result<TitleWrite, ChatStoreError> {
            let user: Option<i64> = tx
                .query_row("SELECT title_is_user FROM chats WHERE chat_id = ?1", [&chat_id], |r| {
                    r.get(0)
                })
                .optional()?;
            match user {
                None => Ok(TitleWrite::NotStored),
                Some(flag) if flag != 0 => Ok(TitleWrite::KeptUserTitle),
                Some(_) => {
                    tx.execute(
                        "UPDATE chats SET title = ?2 WHERE chat_id = ?1",
                        rusqlite::params![chat_id, title],
                    )?;
                    Ok(TitleWrite::Applied)
                }
            }
        })
    }

    /// Archives or unarchives a chat and refreshes `updated_at_ms`.
    pub fn set_archived(&self, chat_id: &str, archived: bool) -> Result<ChatRecord, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        self.update_chat(&chat_id, |tx, now| {
            tx.execute(
                "UPDATE chats SET archived = ?2, updated_at_ms = ?3 WHERE chat_id = ?1",
                rusqlite::params![chat_id, i64::from(archived), now as i64],
            )
        })
    }

    /// Updates a chat's active model and refreshes `updated_at_ms`.
    pub fn set_model(&self, chat_id: &str, model: &str) -> Result<ChatRecord, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let model = validate_model(model)?;
        self.update_chat(&chat_id, |tx, now| {
            tx.execute(
                "UPDATE chats SET model = ?2, updated_at_ms = ?3 WHERE chat_id = ?1",
                rusqlite::params![chat_id, model, now as i64],
            )
        })
    }

    /// Touches `updated_at_ms` to an explicit timestamp (useful for deterministic recency ordering in tests).
    pub fn touch_updated_at(&self, chat_id: &str, updated_at_ms: u64) -> Result<ChatRecord, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let ts = validate_timestamp(updated_at_ms, "updated_at_ms")?;
        let mut db = self.lock();
        db.transaction(|tx| -> Result<ChatRecord, ChatStoreError> {
            let changed = tx.execute(
                "UPDATE chats SET updated_at_ms = ?2 WHERE chat_id = ?1",
                rusqlite::params![chat_id, ts as i64],
            )?;
            if changed == 0 {
                return Err(ChatStoreError::NotFound(chat_id));
            }
            select_chat(tx, &chat_id)?.ok_or_else(|| ChatStoreError::NotFound(chat_id))
        })
    }

    /// Deletes a chat and cascades to all of its `chats_transcript` rows in one transaction.
    /// Returns `true` if the chat existed, `false` otherwise.
    ///
    /// The id is remembered as deleted even when no row existed (a session's first snapshot may not have been
    /// written yet). From then on [`save_snapshot`](SessionSnapshotStore::save_snapshot) for that id is ignored,
    /// so a late save from a session that is still shutting down can not bring the chat back, and
    /// [`create`](Self::create) refuses the id. Deleting twice is fine. Recommended order is still: shut the
    /// session down, then delete.
    pub fn delete(&self, chat_id: &str) -> Result<bool, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let mut db = self.lock();
        db.transaction(|tx| -> Result<bool, ChatStoreError> {
            let deleted = tx.execute("DELETE FROM chats WHERE chat_id = ?1", [&chat_id])?;
            tx.execute(
                "INSERT OR IGNORE INTO chats_deleted (chat_id, deleted_at_ms) VALUES (?1, ?2)",
                rusqlite::params![chat_id, now_ms() as i64],
            )?;
            Ok(deleted > 0)
        })
    }

    /// Appends one serialized transcript entry keyed by `(chat_id, seq)` with `run_id` and `turn`.
    pub fn append_transcript_raw(
        &self,
        chat_id: &str,
        run_id: RunId,
        turn: u32,
        entry_kind: &str,
        payload_json: &str,
        created_at_ms: Option<u64>,
    ) -> Result<TranscriptRow, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        if entry_kind.is_empty() || entry_kind.chars().any(char::is_control) {
            return Err(ChatStoreError::InvalidField {
                field: "entry_kind",
                reason: "empty or control character",
            });
        }
        let run_i64 = i64::try_from(run_id).map_err(|_| ChatStoreError::InvalidField {
            field: "run_id",
            reason: "exceeds i64",
        })?;
        let ts = match created_at_ms {
            Some(ms) => validate_timestamp(ms, "created_at_ms")?,
            None => now_ms(),
        };

        let mut db = self.lock();
        db.transaction(|tx| -> Result<TranscriptRow, ChatStoreError> {
            let prev_updated: Option<i64> = tx
                .query_row("SELECT updated_at_ms FROM chats WHERE chat_id = ?1", [&chat_id], |r| {
                    r.get(0)
                })
                .optional()?;
            let Some(prev_updated) = prev_updated else {
                return Err(ChatStoreError::NotFound(chat_id));
            };

            let next_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq) + 1, 0) FROM chats_transcript WHERE chat_id = ?1",
                [&chat_id],
                |r| r.get(0),
            )?;

            tx.execute(
                "INSERT INTO chats_transcript (chat_id, seq, run_id, turn, entry_kind, payload_json, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    chat_id,
                    next_seq,
                    run_i64,
                    i64::from(turn),
                    entry_kind,
                    payload_json,
                    ts as i64
                ],
            )?;

            let bumped = (ts as i64).max(prev_updated);
            tx.execute(
                "UPDATE chats SET updated_at_ms = ?2 WHERE chat_id = ?1",
                rusqlite::params![chat_id, bumped],
            )?;

            Ok(TranscriptRow {
                chat_id,
                seq: next_seq as u64,
                run_id,
                turn,
                entry_kind: entry_kind.to_owned(),
                payload_json: payload_json.to_owned(),
                created_at_ms: ts,
            })
        })
    }

    /// Reads paged transcript rows for `chat_id`, optionally filtered by `run_id` and `turn`, ordered by `seq ASC`.
    pub fn transcript_rows(
        &self,
        chat_id: &str,
        run_id: Option<RunId>,
        turn: Option<u32>,
        after_seq: Option<u64>,
        limit: u32,
    ) -> Result<TranscriptRowPage, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        check_page_limit(limit)?;

        let mut sql = String::from(
            "SELECT chat_id, seq, run_id, turn, entry_kind, payload_json, created_at_ms
             FROM chats_transcript WHERE chat_id = ?",
        );
        let mut params: Vec<rusqlite::types::Value> = vec![chat_id.into()];

        if let Some(run_id) = run_id {
            let run_i64 = i64::try_from(run_id).map_err(|_| ChatStoreError::InvalidField {
                field: "run_id",
                reason: "exceeds i64",
            })?;
            sql.push_str(" AND run_id = ?");
            params.push(run_i64.into());
        }
        if let Some(turn) = turn {
            sql.push_str(" AND turn = ?");
            params.push(i64::from(turn).into());
        }
        if let Some(after) = after_seq {
            let after_i64 = i64::try_from(after).map_err(|_| ChatStoreError::InvalidField {
                field: "after_seq",
                reason: "exceeds i64",
            })?;
            sql.push_str(" AND seq > ?");
            params.push(after_i64.into());
        }
        sql.push_str(" ORDER BY seq ASC LIMIT ?");
        params.push((i64::from(limit) + 1).into());

        let db = self.lock();
        let mut stmt = db.connection().prepare(&sql)?;
        let mut rows = stmt
            .query_map(
                rusqlite::params_from_iter(params.iter().map(ToSqlOutput::from)),
                row_to_transcript_row,
            )?
            .collect::<Result<Vec<_>, _>>()?;

        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next_seq = if more { rows.last().map(|r| r.seq) } else { None };

        Ok(TranscriptRowPage {
            rows,
            applied_limit: limit,
            next_seq,
        })
    }

    /// Appends one typed [`Entry`] keyed by `(chat_id, seq)` with `run_id` and `turn`.
    pub fn append_entry(
        &self,
        chat_id: &str,
        run_id: RunId,
        turn: u32,
        entry: &Entry,
        created_at_ms: Option<u64>,
    ) -> Result<TranscriptRecord, ChatStoreError> {
        let payload_json =
            serde_json::to_string(entry).map_err(|e| ChatStoreError::Corrupt(format!("serialize entry: {e}")))?;
        let row = self.append_transcript_raw(
            chat_id,
            run_id,
            turn,
            entry_kind_str(entry),
            &payload_json,
            created_at_ms,
        )?;
        Ok(TranscriptRecord {
            seq: row.seq,
            run: row.run_id,
            turn: row.turn,
            entry: entry.clone(),
        })
    }

    /// Reads typed paged transcript entries for `chat_id`, optionally filtered by `run_id` and `turn`.
    pub fn transcript(
        &self,
        chat_id: &str,
        run_id: Option<RunId>,
        turn: Option<u32>,
        after_seq: Option<u64>,
        limit: u32,
    ) -> Result<TranscriptPage, ChatStoreError> {
        let raw = self.transcript_rows(chat_id, run_id, turn, after_seq, limit)?;
        let records = raw
            .rows
            .into_iter()
            .map(decode_transcript_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(TranscriptPage {
            records,
            applied_limit: raw.applied_limit,
            next_seq: raw.next_seq,
        })
    }

    /// Reopens a persisted chat, returning its metadata and full resumable [`SessionSnapshot`].
    pub fn reopen(&self, chat_id: &str) -> Result<Option<ReopenedChat>, ChatStoreError> {
        let chat_id = validate_id(chat_id)?;
        let mut db = self.lock();
        db.transaction(|tx| load_reopened_from_conn(tx, &chat_id))
    }

    fn update_chat<F>(&self, chat_id: &str, f: F) -> Result<ChatRecord, ChatStoreError>
    where
        F: FnOnce(&rusqlite::Transaction<'_>, u64) -> rusqlite::Result<usize>,
    {
        let mut db = self.lock();
        db.transaction(|tx| -> Result<ChatRecord, ChatStoreError> {
            let prev: Option<i64> = tx
                .query_row("SELECT updated_at_ms FROM chats WHERE chat_id = ?1", [chat_id], |r| {
                    r.get(0)
                })
                .optional()?;
            let Some(prev) = prev else {
                return Err(ChatStoreError::NotFound(chat_id.to_owned()));
            };
            let ts = now_ms().max(prev.max(0) as u64);
            let changed = f(tx, ts)?;
            if changed == 0 {
                return Err(ChatStoreError::NotFound(chat_id.to_owned()));
            }
            select_chat(tx, chat_id)?.ok_or_else(|| ChatStoreError::NotFound(chat_id.to_owned()))
        })
    }
}

impl From<ChatStoreError> for SnapshotError {
    fn from(err: ChatStoreError) -> Self {
        match err {
            ChatStoreError::Corrupt(msg) => SnapshotError::Corrupt(msg),
            other => SnapshotError::Io(other.to_string()),
        }
    }
}

impl SessionSnapshotStore for SqliteChatStore {
    fn save_snapshot(&self, snapshot: &SessionSnapshot) -> Result<(), SnapshotError> {
        let chat_id = validate_id(&snapshot.session_id)?;
        let model = validate_model(&snapshot.model)?;
        let workspace = if snapshot.workspace.as_os_str().is_empty() {
            None
        } else {
            validate_workspace(Some(snapshot.workspace.as_path()))?
        };
        let revision_i64 =
            i64::try_from(snapshot.revision).map_err(|_| SnapshotError::Io("snapshot revision exceeds i64".into()))?;
        let last_run_i64 =
            i64::try_from(snapshot.last_run).map_err(|_| SnapshotError::Io("last_run exceeds i64".into()))?;
        let next_queue_i64 =
            i64::try_from(snapshot.next_queue_id).map_err(|_| SnapshotError::Io("next_queue_id exceeds i64".into()))?;
        if !snapshot.usd.is_finite() || snapshot.usd < 0.0 {
            return Err(SnapshotError::Io(format!("invalid cost {}", snapshot.usd)));
        }

        let runs_json = serde_json::to_string(&snapshot.runs).map_err(|e| SnapshotError::Io(e.to_string()))?;
        let queue_json = serde_json::to_string(&snapshot.queue).map_err(|e| SnapshotError::Io(e.to_string()))?;
        let checklist_json = if snapshot.checklist.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&snapshot.checklist).map_err(|e| SnapshotError::Io(e.to_string()))?
        };
        let checklist_revision = i64::try_from(snapshot.checklist.revision)
            .map_err(|_| SnapshotError::Io("checklist revision exceeds i64".into()))?;
        let changes_json = serde_json::to_string(&snapshot.changes).map_err(|e| SnapshotError::Io(e.to_string()))?;
        let status = ChatStatus::from_runs(&snapshot.runs).as_str();
        let pending_prompts_json =
            serde_json::to_string(&snapshot.pending_prompts).map_err(|e| SnapshotError::Io(e.to_string()))?;
        let goal_json = match &snapshot.goal {
            Some(goal) => serde_json::to_string(goal).map_err(|e| SnapshotError::Io(e.to_string()))?,
            None => String::new(),
        };
        let tasks_json = serde_json::to_string(&snapshot.tasks).map_err(|e| SnapshotError::Io(e.to_string()))?;

        // Serialize new transcript entries outside the lock? Inside tx we know stored_count,
        // or pre-serialize only once we check revision. Transaction holds lock briefly.
        let mut db = self.lock();
        db.transaction(|tx| -> Result<(), ChatStoreError> {
            let existing: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT revision, updated_at_ms FROM chats WHERE chat_id = ?1",
                    [&chat_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            if let Some((stored_rev, _)) = existing
                && stored_rev >= revision_i64
            {
                return Ok(());
            }
            // A late save for a deleted chat is dropped, not an error: the session that sent it is shutting down.
            if existing.is_none() && is_deleted(tx, &chat_id)? {
                return Ok(());
            }

            let now = now_ms();
            if let Some((_, prev_updated)) = existing {
                let bumped = (now as i64).max(prev_updated);
                tx.execute(
                    "UPDATE chats SET
                        workspace = ?2,
                        model = ?3,
                        mode = ?4,
                        updated_at_ms = ?5,
                        revision = ?6,
                        turns = ?7,
                        last_run = ?8,
                        usage_input = ?9,
                        usage_cache_write = ?10,
                        usage_cache_read = ?11,
                        usage_output = ?12,
                        usage_reasoning = ?13,
                        usd = ?14,
                        queue_held = ?15,
                        next_queue_id = ?16,
                        runs_json = ?17,
                        queue_json = ?18,
                        checklist_json = ?19,
                        checklist_revision = ?20,
                        changes_json = ?21,
                        status = ?22,
                        pending_prompts_json = ?23,
                        goal_json = ?24,
                        tasks_json = ?25
                     WHERE chat_id = ?1",
                    rusqlite::params![
                        chat_id,
                        workspace,
                        model,
                        mode_str(snapshot.mode),
                        bumped,
                        revision_i64,
                        i64::from(snapshot.turns),
                        last_run_i64,
                        i64::from(snapshot.usage.input),
                        i64::from(snapshot.usage.cache_write),
                        i64::from(snapshot.usage.cache_read),
                        i64::from(snapshot.usage.output),
                        i64::from(snapshot.usage.reasoning),
                        snapshot.usd,
                        i64::from(snapshot.queue_held),
                        next_queue_i64,
                        runs_json,
                        queue_json,
                        checklist_json,
                        checklist_revision,
                        changes_json,
                        status,
                        pending_prompts_json,
                        goal_json,
                        tasks_json,
                    ],
                )?;
            } else {
                let title = derive_title(snapshot);
                tx.execute(
                    "INSERT INTO chats (
                        chat_id, workspace, title, model, mode, archived,
                        created_at_ms, updated_at_ms, revision, turns, last_run,
                        usage_input, usage_cache_write, usage_cache_read, usage_output, usage_reasoning, usd,
                        queue_held, next_queue_id, runs_json, queue_json, checklist_json, checklist_revision, changes_json,
                        status, pending_prompts_json, goal_json, tasks_json
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, 0,
                        ?6, ?6, ?7, ?8, ?9,
                        ?10, ?11, ?12, ?13, ?14, ?15,
                        ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26
                     )",
                    rusqlite::params![
                        chat_id,
                        workspace,
                        title,
                        model,
                        mode_str(snapshot.mode),
                        now as i64,
                        revision_i64,
                        i64::from(snapshot.turns),
                        last_run_i64,
                        i64::from(snapshot.usage.input),
                        i64::from(snapshot.usage.cache_write),
                        i64::from(snapshot.usage.cache_read),
                        i64::from(snapshot.usage.output),
                        i64::from(snapshot.usage.reasoning),
                        snapshot.usd,
                        i64::from(snapshot.queue_held),
                        next_queue_i64,
                        runs_json,
                        queue_json,
                        checklist_json,
                        checklist_revision,
                        changes_json,
                        status,
                        pending_prompts_json,
                        goal_json,
                        tasks_json,
                    ],
                )?;
            }

            let stored_next_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq) + 1, 0) FROM chats_transcript WHERE chat_id = ?1",
                [&chat_id],
                |r| r.get(0),
            )?;
            let stored_count = usize::try_from(stored_next_seq)
                .map_err(|_| ChatStoreError::Corrupt("negative transcript seq".into()))?;
            if snapshot.transcript.len() < stored_count {
                return Err(ChatStoreError::Corrupt(format!(
                    "snapshot transcript shrank from {stored_count} to {}",
                    snapshot.transcript.len()
                )));
            }

            let mut stmt = tx.prepare(
                "INSERT INTO chats_transcript (chat_id, seq, run_id, turn, entry_kind, payload_json, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for (offset, rec) in snapshot.transcript[stored_count..].iter().enumerate() {
                let expected_seq = (stored_count + offset) as u64;
                if rec.seq != expected_seq {
                    return Err(ChatStoreError::Corrupt(format!(
                        "transcript record at {expected_seq} has non-contiguous seq {}",
                        rec.seq
                    )));
                }
                let seq_i64 =
                    i64::try_from(rec.seq).map_err(|_| ChatStoreError::Corrupt("transcript seq exceeds i64".into()))?;
                let run_i64 =
                    i64::try_from(rec.run).map_err(|_| ChatStoreError::Corrupt("transcript run exceeds i64".into()))?;
                let payload_json = serde_json::to_string(&rec.entry)
                    .map_err(|e| ChatStoreError::Corrupt(format!("serialize entry: {e}")))?;
                stmt.execute(rusqlite::params![
                    chat_id,
                    seq_i64,
                    run_i64,
                    i64::from(rec.turn),
                    entry_kind_str(&rec.entry),
                    payload_json,
                    now as i64,
                ])?;
            }
            Ok(())
        })
        .map_err(SnapshotError::from)
    }

    fn set_title(&self, session_id: &str, title: &str) -> Result<TitleWrite, SnapshotError> {
        self.set_auto_title(session_id, title).map_err(SnapshotError::from)
    }

    fn load_snapshot(&self, session_id: &str) -> Result<Option<SessionSnapshot>, SnapshotError> {
        if validate_id(session_id).is_err() {
            return Ok(None);
        }
        let mut db = self.lock();
        db.transaction(|tx| load_reopened_from_conn(tx, session_id))
            .map(|opt| opt.map(|r| r.snapshot))
            .map_err(SnapshotError::from)
    }
}

fn is_deleted(conn: &rusqlite::Connection, chat_id: &str) -> Result<bool, ChatStoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM chats_deleted WHERE chat_id = ?1)",
        [chat_id],
        |r| r.get(0),
    )?)
}

fn load_reopened_from_conn(conn: &rusqlite::Connection, chat_id: &str) -> Result<Option<ReopenedChat>, ChatStoreError> {
    let sql = format!(
        "SELECT {CHAT_COLUMNS}, revision, queue_held, next_queue_id, runs_json, queue_json, checklist_json, changes_json,
                pending_prompts_json, goal_json, tasks_json
         FROM chats WHERE chat_id = ?1"
    );
    let row = conn
        .query_row(&sql, [chat_id], |r| {
            let chat = row_to_chat(r)?;
            let revision_raw: i64 = r.get(17)?;
            let queue_held_raw: i64 = r.get(18)?;
            let next_queue_raw: i64 = r.get(19)?;
            let runs_json: String = r.get(20)?;
            let queue_json: String = r.get(21)?;
            let checklist_json: String = r.get(22)?;
            let changes_json: String = r.get(23)?;
            let pending_prompts_json: String = r.get(24)?;
            let goal_json: String = r.get(25)?;
            let tasks_json: String = r.get(26)?;
            Ok((
                chat,
                revision_raw,
                queue_held_raw,
                next_queue_raw,
                runs_json,
                queue_json,
                checklist_json,
                changes_json,
                pending_prompts_json,
                goal_json,
                tasks_json,
            ))
        })
        .optional()?;

    let Some((
        chat,
        revision_raw,
        queue_held_raw,
        next_queue_raw,
        runs_json,
        queue_json,
        checklist_json,
        changes_json,
        pending_prompts_json,
        goal_json,
        tasks_json,
    )) = row
    else {
        return Ok(None);
    };
    let checklist: crate::checklist::ChecklistSnapshot = if checklist_json.is_empty() {
        Default::default()
    } else {
        serde_json::from_str(&checklist_json).map_err(|e| ChatStoreError::Corrupt(format!("checklist_json: {e}")))?
    };

    let revision = u64::try_from(revision_raw).map_err(|_| ChatStoreError::Corrupt("negative revision".into()))?;
    let next_queue_id: QueueId =
        u64::try_from(next_queue_raw).map_err(|_| ChatStoreError::Corrupt("negative next_queue_id".into()))?;
    let runs: Vec<RunRecord> =
        serde_json::from_str(&runs_json).map_err(|e| ChatStoreError::Corrupt(format!("runs_json: {e}")))?;
    let queue: Vec<QueuedPrompt> =
        serde_json::from_str(&queue_json).map_err(|e| ChatStoreError::Corrupt(format!("queue_json: {e}")))?;

    let changes: Vec<crate::ChangeRecord> =
        serde_json::from_str(&changes_json).map_err(|e| ChatStoreError::Corrupt(format!("changes_json: {e}")))?;
    let pending_prompts: Vec<crate::PendingPrompt> = serde_json::from_str(&pending_prompts_json)
        .map_err(|e| ChatStoreError::Corrupt(format!("pending_prompts_json: {e}")))?;

    let goal: Option<crate::GoalStatus> = if goal_json.is_empty() {
        None
    } else {
        Some(serde_json::from_str(&goal_json).map_err(|e| ChatStoreError::Corrupt(format!("goal_json: {e}")))?)
    };
    let tasks: Vec<crate::TaskSnapshot> =
        serde_json::from_str(&tasks_json).map_err(|e| ChatStoreError::Corrupt(format!("tasks_json: {e}")))?;

    let mut stmt = conn.prepare(
        "SELECT chat_id, seq, run_id, turn, entry_kind, payload_json, created_at_ms
         FROM chats_transcript WHERE chat_id = ?1 ORDER BY seq ASC",
    )?;
    let raw_rows = stmt
        .query_map([chat_id], row_to_transcript_row)?
        .collect::<Result<Vec<_>, _>>()?;
    let transcript = raw_rows
        .into_iter()
        .map(decode_transcript_row)
        .collect::<Result<Vec<_>, _>>()?;

    // No column of its own: the reason lives on the run, inside runs_json.
    let last_finish = runs.iter().rev().find_map(|run| run.finish.clone());
    let snapshot = SessionSnapshot {
        version: SNAPSHOT_VERSION,
        session_id: chat.chat_id.clone(),
        revision,
        workspace: chat.workspace.clone().unwrap_or_default(),
        model: chat.model.clone(),
        mode: chat.mode,
        turns: chat.turns,
        usage: chat.usage,
        usd: chat.usd,
        last_run: chat.last_run,
        runs,
        transcript,
        queue,
        queue_held: queue_held_raw != 0,
        next_queue_id,
        last_finish,
        checklist,
        pending_prompts,
        changes,
        goal,
        tasks,
    };

    Ok(Some(ReopenedChat { chat, snapshot }))
}

fn decode_transcript_row(row: TranscriptRow) -> Result<TranscriptRecord, ChatStoreError> {
    let entry: Entry = serde_json::from_str(&row.payload_json)
        .map_err(|e| ChatStoreError::Corrupt(format!("transcript seq {}: {e}", row.seq)))?;
    Ok(TranscriptRecord {
        seq: row.seq,
        run: row.run_id,
        turn: row.turn,
        entry,
    })
}

fn entry_kind_str(entry: &Entry) -> &'static str {
    match entry {
        Entry::User(_) => "user",
        Entry::UserBlocks(_) => "user_blocks",
        Entry::Assistant(_) => "assistant",
        Entry::ToolResults { .. } => "tool_results",
        Entry::System(_) => "system",
        Entry::Compaction(_) => "compaction",
    }
}

fn derive_title(snapshot: &SessionSnapshot) -> String {
    let raw = snapshot
        .runs
        .first()
        .map(|r| r.prompt.as_str())
        .or_else(|| {
            snapshot.transcript.iter().find_map(|rec| match &rec.entry {
                Entry::User(text) => Some(text.as_str()),
                _ => None,
            })
        })
        .unwrap_or("New chat");
    crate::title::title_from_prompt(raw)
}

fn select_chat(conn: &rusqlite::Connection, chat_id: &str) -> Result<Option<ChatRecord>, ChatStoreError> {
    let sql = format!("SELECT {CHAT_COLUMNS} FROM chats WHERE chat_id = ?1");
    Ok(conn.query_row(&sql, [chat_id], row_to_chat).optional()?)
}

fn row_to_chat(row: &Row<'_>) -> rusqlite::Result<ChatRecord> {
    let workspace_raw: Option<String> = row.get(1)?;
    let mode_raw: String = row.get(4)?;
    let archived_raw: i64 = row.get(5)?;
    let created_raw: i64 = row.get(6)?;
    let updated_raw: i64 = row.get(7)?;
    let turns_raw: i64 = row.get(8)?;
    let last_run_raw: i64 = row.get(9)?;
    let usage_input: i64 = row.get(10)?;
    let usage_cache_write: i64 = row.get(11)?;
    let usage_cache_read: i64 = row.get(12)?;
    let usage_output: i64 = row.get(13)?;
    let usage_reasoning: i64 = row.get(14)?;
    let status_raw: String = row.get(16)?;

    let conv = |col: usize, msg: &str| {
        rusqlite::Error::FromSqlConversionFailure(
            col,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, msg)),
        )
    };

    let mode = match mode_raw.as_str() {
        "build" => Mode::Build,
        "plan" => Mode::Plan,
        _ => return Err(conv(4, &format!("unknown mode {mode_raw}"))),
    };

    let status = ChatStatus::parse(&status_raw).ok_or_else(|| conv(16, &format!("unknown status {status_raw}")))?;

    Ok(ChatRecord {
        chat_id: row.get(0)?,
        workspace: workspace_raw.map(PathBuf::from),
        title: row.get(2)?,
        model: row.get(3)?,
        mode,
        archived: archived_raw != 0,
        created_at_ms: u64::try_from(created_raw).map_err(|_| conv(6, "negative created_at_ms"))?,
        updated_at_ms: u64::try_from(updated_raw).map_err(|_| conv(7, "negative updated_at_ms"))?,
        turns: u32::try_from(turns_raw).map_err(|_| conv(8, "invalid turns"))?,
        last_run: u64::try_from(last_run_raw).map_err(|_| conv(9, "negative last_run"))?,
        usage: Usage {
            input: u32::try_from(usage_input).map_err(|_| conv(10, "invalid usage_input"))?,
            cache_write: u32::try_from(usage_cache_write).map_err(|_| conv(11, "invalid usage_cache_write"))?,
            cache_read: u32::try_from(usage_cache_read).map_err(|_| conv(12, "invalid usage_cache_read"))?,
            output: u32::try_from(usage_output).map_err(|_| conv(13, "invalid usage_output"))?,
            reasoning: u32::try_from(usage_reasoning).map_err(|_| conv(14, "invalid usage_reasoning"))?,
        },
        usd: row.get(15)?,
        status,
    })
}

fn row_to_transcript_row(row: &Row<'_>) -> rusqlite::Result<TranscriptRow> {
    let seq_raw: i64 = row.get(1)?;
    let run_raw: i64 = row.get(2)?;
    let turn_raw: i64 = row.get(3)?;
    let created_raw: i64 = row.get(6)?;
    let conv = |col: usize, msg: &str| {
        rusqlite::Error::FromSqlConversionFailure(
            col,
            rusqlite::types::Type::Integer,
            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, msg)),
        )
    };
    Ok(TranscriptRow {
        chat_id: row.get(0)?,
        seq: u64::try_from(seq_raw).map_err(|_| conv(1, "negative seq"))?,
        run_id: u64::try_from(run_raw).map_err(|_| conv(2, "negative run_id"))?,
        turn: u32::try_from(turn_raw).map_err(|_| conv(3, "invalid turn"))?,
        entry_kind: row.get(4)?,
        payload_json: row.get(5)?,
        created_at_ms: u64::try_from(created_raw).map_err(|_| conv(6, "negative created_at_ms"))?,
    })
}

fn mode_str(mode: Mode) -> &'static str {
    match mode {
        Mode::Build => "build",
        Mode::Plan => "plan",
    }
}

fn now_ms() -> u64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    ms.min(i64::MAX as u128) as u64
}

fn validate_timestamp(ms: u64, field: &'static str) -> Result<u64, ChatStoreError> {
    if ms > i64::MAX as u64 {
        return Err(ChatStoreError::InvalidField {
            field,
            reason: "exceeds i64",
        });
    }
    Ok(ms)
}

fn validate_id(id: &str) -> Result<String, ChatStoreError> {
    if id.is_empty() || id.chars().all(char::is_whitespace) {
        return Err(ChatStoreError::InvalidField {
            field: "chat_id",
            reason: "empty",
        });
    }
    if id.chars().count() > 128 {
        return Err(ChatStoreError::InvalidField {
            field: "chat_id",
            reason: "too long",
        });
    }
    if id.chars().any(char::is_control) {
        return Err(ChatStoreError::InvalidField {
            field: "chat_id",
            reason: "control character",
        });
    }
    Ok(id.to_owned())
}

fn validate_title(title: &str) -> Result<String, ChatStoreError> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(ChatStoreError::InvalidField {
            field: "title",
            reason: "empty",
        });
    }
    if trimmed.chars().count() > 500 {
        return Err(ChatStoreError::InvalidField {
            field: "title",
            reason: "too long",
        });
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ChatStoreError::InvalidField {
            field: "title",
            reason: "control character",
        });
    }
    Ok(trimmed.to_owned())
}

fn validate_model(model: &str) -> Result<String, ChatStoreError> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err(ChatStoreError::InvalidField {
            field: "model",
            reason: "empty",
        });
    }
    if trimmed.chars().count() > 256 {
        return Err(ChatStoreError::InvalidField {
            field: "model",
            reason: "too long",
        });
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ChatStoreError::InvalidField {
            field: "model",
            reason: "control character",
        });
    }
    Ok(trimmed.to_owned())
}

fn validate_workspace(workspace: Option<&Path>) -> Result<Option<String>, ChatStoreError> {
    let Some(path) = workspace else {
        return Ok(None);
    };
    let s = path.to_str().ok_or(ChatStoreError::InvalidField {
        field: "workspace",
        reason: "must be valid UTF-8",
    })?;
    if s.is_empty() || s.chars().all(char::is_whitespace) {
        return Err(ChatStoreError::InvalidField {
            field: "workspace",
            reason: "empty",
        });
    }
    if s.chars().any(char::is_control) {
        return Err(ChatStoreError::InvalidField {
            field: "workspace",
            reason: "control character",
        });
    }
    Ok(Some(s.to_owned()))
}

/// Turns arbitrary user text into a safe FTS5 `MATCH` expression: every indexable character run becomes a
/// separately quoted term, so operators (`OR`, `AND`, `NOT`, `NEAR`, `*`, `:`, `^`, `-`, `(` ...), stray quotes
/// and column filters can never alter the query. Terms are implicitly ANDed. An empty result means "no hits".
fn fts_match_expr(text: &str) -> String {
    const MAX_TERMS: usize = 32;
    let mut terms = Vec::new();
    let mut term = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            term.push(ch);
        } else if !term.is_empty() {
            terms.push(format!("\"{}\"", term.replace('"', "\"\"")));
            term.clear();
            if terms.len() == MAX_TERMS {
                break;
            }
        }
    }
    if !term.is_empty() && terms.len() < MAX_TERMS {
        terms.push(format!("\"{}\"", term.replace('"', "\"\"")));
    }
    terms.join(" ")
}

fn check_page_limit(limit: u32) -> Result<(), ChatStoreError> {
    if (1..=CHAT_PAGE_MAX).contains(&limit) {
        Ok(())
    } else {
        Err(ChatStoreError::PageLimit {
            max: CHAT_PAGE_MAX,
            got: limit,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_agent::{AssistantBlock, CallResult, Entry};

    fn create(store: &SqliteChatStore, id: &str, title: &str, workspace: Option<&str>) {
        let mut new = NewChat::new(id, title, "m");
        new.workspace = workspace.map(PathBuf::from);
        store.create(new).unwrap();
    }

    fn append(store: &SqliteChatStore, id: &str, entry: Entry) -> u64 {
        store.append_entry(id, 1, 1, &entry, None).unwrap().seq
    }

    fn user(store: &SqliteChatStore, id: &str, text: &str) -> u64 {
        append(store, id, Entry::User(text.into()))
    }

    fn assistant(store: &SqliteChatStore, id: &str, text: &str) -> u64 {
        append(store, id, Entry::Assistant(vec![AssistantBlock::Text(text.into())]))
    }

    fn search(store: &SqliteChatStore, text: &str) -> Vec<ChatSearchHit> {
        store
            .search(&ChatSearchQuery {
                text: text.into(),
                ..Default::default()
            })
            .unwrap()
    }

    fn fixture() -> SqliteChatStore {
        let store = SqliteChatStore::open_in_memory().unwrap();
        create(&store, "c1", "Rust search engine", Some("/w1"));
        create(&store, "c2", "Rust search engine", Some("/w2"));
        user(&store, "c1", "hello fts world");
        assistant(&store, "c1", "the fts index works");
        user(&store, "c1", "fts fts fts again");
        user(&store, "c2", "unrelated message");
        store
    }

    #[test]
    fn fts5_index_is_created_by_the_bundled_sqlite() {
        let store = SqliteChatStore::open_in_memory().unwrap();
        let tables: i64 = store
            .lock()
            .connection()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'chats_fts'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 1);
    }

    #[test]
    fn search_ranks_transcript_hits_and_excludes_tool_output() {
        let store = fixture();
        append(
            &store,
            "c1",
            Entry::ToolResults {
                results: vec![CallResult {
                    id: "call".into(),
                    text: "fts secret tool output".into(),
                    is_error: false,
                }],
                notes: vec![],
            },
        );
        let hits = search(&store, "fts");
        assert_eq!(hits.len(), 3, "tool output must not be indexed: {hits:#?}");
        assert!(hits.iter().all(|hit| hit.chat_id == "c1"));
        assert!(hits.iter().all(|hit| hit.seq.is_some()));
        assert!(hits.iter().all(|hit| hit.snippet.to_lowercase().contains("fts")));
        assert!(hits.windows(2).all(|pair| pair[0].rank <= pair[1].rank));
    }

    #[test]
    fn search_indexes_titles_with_a_none_seq() {
        let store = fixture();
        let hits = search(&store, "Rust");
        assert_eq!(hits.len(), 2);
        assert!(
            hits.iter()
                .all(|hit| hit.seq.is_none() && hit.title == "Rust search engine")
        );
        let renamed = store.rename("c1", "Rust renamed").unwrap();
        assert_eq!(renamed.title, "Rust renamed");
        assert_eq!(search(&store, "Rust").len(), 2);
        assert_eq!(search(&store, "renamed").len(), 1);
        assert_eq!(search(&store, "engine").len(), 1);
    }

    #[test]
    fn search_filters_workspace_and_archived_chats() {
        let store = fixture();
        let scoped = store
            .search(&ChatSearchQuery {
                text: "Rust".into(),
                workspace: Some(PathBuf::from("/w1")),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].chat_id, "c1");

        store.set_archived("c2", true).unwrap();
        assert_eq!(search(&store, "Rust").len(), 1);
        let all = store
            .search(&ChatSearchQuery {
                text: "Rust".into(),
                include_archived: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn delete_removes_all_hits() {
        let store = fixture();
        assert_eq!(search(&store, "fts").len(), 3);
        assert!(store.delete("c1").unwrap());
        assert!(search(&store, "fts").is_empty());
        assert_eq!(search(&store, "Rust").len(), 1);
        assert!(!store.delete("c1").unwrap());
    }

    #[test]
    fn search_escapes_fts_operators_and_special_characters() {
        let store = fixture();
        // None of these may become a syntax error or a query injection.
        for text in [
            "\"fts\" OR (-NEAR/2: *) ^",
            "fts' OR chats_fts.body : 'engine",
            "((()))",
            "\"\"\"",
            "-fts",
            "fts*",
            "",
        ] {
            store
                .search(&ChatSearchQuery {
                    text: text.into(),
                    ..Default::default()
                })
                .unwrap();
        }
        assert_eq!(search(&store, "fts!!!").len(), 3);
        assert_eq!(search(&store, "\"fts\"").len(), 3);
        assert_eq!(fts_match_expr("a\"b OR c"), "\"a\" \"b\" \"OR\" \"c\"");
    }

    #[test]
    fn search_honours_the_limit() {
        let store = fixture();
        let hits = store
            .search(&ChatSearchQuery {
                text: "fts".into(),
                limit: 2,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert!(
            store
                .search(&ChatSearchQuery {
                    text: "fts".into(),
                    limit: 0,
                    ..Default::default()
                })
                .is_err()
        );
    }

    #[test]
    fn migration_backfills_a_version_one_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let mut db = Database::open(&path, &[SchemaModule::new(CHATS_SCHEMA_OWNER, &MIGRATIONS[..1])]).unwrap();
            db.transaction(|tx| -> Result<(), ChatStoreError> {
                tx.execute_batch(
                    "INSERT INTO chats (chat_id, title, model, mode, created_at_ms, updated_at_ms)
                     VALUES ('old', 'Legacy title', 'm', 'build', 1, 1);
                     INSERT INTO chats_transcript
                        (chat_id, seq, run_id, turn, entry_kind, payload_json, created_at_ms)
                     VALUES ('old', 0, 1, 1, 'user', '{\"user\":\"ancient searchable phrase\"}', 1);",
                )?;
                Ok(())
            })
            .unwrap();
        }

        let store = SqliteChatStore::open(&path).unwrap();
        let hits = search(&store, "ancient");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chat_id, "old");
        assert_eq!(hits[0].seq, Some(0));
        assert!(hits[0].snippet.contains("ancient"));
        let titles = search(&store, "Legacy");
        assert_eq!(titles.len(), 1);
        assert!(titles[0].seq.is_none());

        // Reopening is idempotent and the newly migrated DB keeps indexing fresh appends.
        let reopened = SqliteChatStore::open(&path).unwrap();
        user(&reopened, "old", "a brand new phrase");
        assert_eq!(search(&reopened, "brand").len(), 1);
    }

    fn run(state: RunState, detail: Option<&str>) -> RunRecord {
        RunRecord {
            run: 1,
            prompt: "p".into(),
            state,
            detail: detail.map(str::to_owned),
            finish: None,
        }
    }

    #[test]
    fn status_follows_the_last_run() {
        assert_eq!(ChatStatus::from_runs(&[]), ChatStatus::Idle);
        let cases = [
            (run(RunState::Finished, None), ChatStatus::Idle),
            (run(RunState::Running, None), ChatStatus::Running),
            (run(RunState::Cancelling, None), ChatStatus::Running),
            (run(RunState::AwaitingApproval, None), ChatStatus::AwaitingApproval),
            (run(RunState::AwaitingInput, None), ChatStatus::AwaitingInput),
            (run(RunState::Cancelled, None), ChatStatus::Interrupted),
            (run(RunState::Failed, Some("budget")), ChatStatus::Failed),
            (run(RunState::Failed, None), ChatStatus::Failed),
            (
                run(RunState::Failed, Some(INTERRUPTED_BY_RESTART)),
                ChatStatus::Interrupted,
            ),
        ];
        for (record, expected) in cases {
            assert_eq!(
                ChatStatus::from_runs(&[run(RunState::Failed, None), record.clone()]),
                expected,
                "{record:?}"
            );
            assert_eq!(ChatStatus::parse(expected.as_str()), Some(expected));
        }
        assert_eq!(ChatStatus::parse("bogus"), None);
        assert_eq!(ChatStatus::Running.at_rest(), ChatStatus::Interrupted);
        assert_eq!(ChatStatus::AwaitingApproval.at_rest(), ChatStatus::Interrupted);
        assert_eq!(ChatStatus::AwaitingInput.at_rest(), ChatStatus::Interrupted);
        assert_eq!(ChatStatus::Failed.at_rest(), ChatStatus::Failed);
        assert_eq!(ChatStatus::Idle.at_rest(), ChatStatus::Idle);
    }

    #[test]
    fn status_migration_backfills_from_the_last_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pre-status.db");
        let state = |name: &str, detail: Option<&str>| {
            let detail = detail.map_or("null".to_owned(), |text| format!("\"{text}\""));
            format!(
                "[{{\"run\":1,\"prompt\":\"p\",\"state\":\"finished\",\"detail\":null}},                  {{\"run\":2,\"prompt\":\"p\",\"state\":\"{name}\",\"detail\":{detail}}}]"
            )
        };
        let rows = [
            ("c-idle", "[]".to_owned()),
            ("c-done", state("finished", None)),
            ("c-run", state("running", None)),
            ("c-approval", state("awaiting_approval", None)),
            ("c-input", state("awaiting_input", None)),
            ("c-failed", state("failed", Some("budget"))),
            ("c-restart", state("failed", Some(INTERRUPTED_BY_RESTART))),
            ("c-cancelled", state("cancelled", None)),
        ];
        {
            let mut db = Database::open(&path, &[SchemaModule::new(CHATS_SCHEMA_OWNER, &MIGRATIONS[..3])]).unwrap();
            db.transaction(|tx| -> Result<(), ChatStoreError> {
                for (id, runs) in &rows {
                    tx.execute(
                        "INSERT INTO chats (chat_id, title, model, mode, created_at_ms, updated_at_ms, runs_json)
                         VALUES (?1, 't', 'm', 'build', 1, 1, ?2)",
                        rusqlite::params![id, runs],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        }
        let store = SqliteChatStore::open(&path).unwrap();
        let expected = [
            ("c-idle", ChatStatus::Idle),
            ("c-done", ChatStatus::Idle),
            ("c-run", ChatStatus::Running),
            ("c-approval", ChatStatus::AwaitingApproval),
            ("c-input", ChatStatus::AwaitingInput),
            ("c-failed", ChatStatus::Failed),
            ("c-restart", ChatStatus::Interrupted),
            ("c-cancelled", ChatStatus::Interrupted),
        ];
        for (id, status) in expected {
            assert_eq!(store.get(id).unwrap().unwrap().status, status, "{id}");
        }
    }
}
