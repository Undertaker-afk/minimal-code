//! Schema for the `history` owner: the append-only, session-scoped task event log.
//!
//! `mc-db` ships only the DDL and [`next_seq`]; the insert/idempotency/query logic lives in the history
//! crate and runs inside [`Database::transaction`](crate::Database::transaction). Contract (v1):
//!
//! * Primary key `(session_id, seq)`; `seq` is a positive integer taken from [`next_seq`] inside the same
//!   transaction as the insert. The counter lives in `history_seq`, so a `seq` is never
//!   reused even if rows are pruned later.
//! * `UNIQUE (session_id, event_key)` backs idempotent inserts. The caller looks the key up first and
//!   calls [`next_seq`] only when it will insert, so a replayed event does not burn a `seq`.
//! * Rows are immutable: `UPDATE` aborts. `DELETE` is allowed for retention pruning.
//! * Enum columns are `CHECK`-constrained to the documented values; ids are opaque `TEXT`; token and
//!   micro-dollar counters are non-negative integers; `model`, `provider`, `branch`, `transcript_ref`,
//!   `diff_ref` and `reason` are nullable.
//! * Indexes: `(session_id, task_id, seq)` and `(session_id, phase, seq)`; the primary key covers
//!   per-session `seq` ranges and the unique key covers `event_key` lookups.

use rusqlite::Transaction;

use crate::{DbError, Migration, SchemaModule};

/// Owner name of this module.
pub const OWNER: &str = "history";

const V1: &str = "
CREATE TABLE history_records (
    session_id          TEXT    NOT NULL,
    seq                 INTEGER NOT NULL CHECK (seq > 0),
    event_key           TEXT    NOT NULL,
    task_id             TEXT    NOT NULL,
    attempt_id          TEXT    NOT NULL,
    recorded_at_ms      INTEGER NOT NULL,
    kind                TEXT    NOT NULL CHECK (kind IN ('transition', 'usage', 'annotation')),
    phase               TEXT    NOT NULL CHECK (phase IN (
        'queued', 'starting', 'running', 'waiting_input', 'waiting_approval',
        'cancelling', 'succeeded', 'failed', 'cancelled', 'interrupted')),
    role                TEXT    NOT NULL CHECK (role IN ('explore', 'review', 'implement')),
    title               TEXT    NOT NULL,
    model               TEXT,
    provider            TEXT,
    sandbox             TEXT    NOT NULL CHECK (sandbox IN ('off', 'pending', 'enforced', 'unavailable')),
    branch              TEXT,
    checks              TEXT    NOT NULL CHECK (checks IN ('none', 'pending', 'passed', 'failed')),
    reserved_tokens     INTEGER NOT NULL CHECK (reserved_tokens >= 0),
    spent_tokens        INTEGER NOT NULL CHECK (spent_tokens >= 0),
    reserved_usd_micros INTEGER NOT NULL CHECK (reserved_usd_micros >= 0),
    spent_usd_micros    INTEGER NOT NULL CHECK (spent_usd_micros >= 0),
    transcript_ref      TEXT,
    diff_ref            TEXT,
    reason              TEXT,
    PRIMARY KEY (session_id, seq)
) WITHOUT ROWID;

CREATE UNIQUE INDEX history_records_event_key ON history_records (session_id, event_key);

CREATE INDEX history_records_task ON history_records (session_id, task_id, seq);
CREATE INDEX history_records_phase ON history_records (session_id, phase, seq);

CREATE TABLE history_seq (
    session_id TEXT    PRIMARY KEY,
    last_seq   INTEGER NOT NULL CHECK (last_seq > 0)
) WITHOUT ROWID;

CREATE TRIGGER history_records_immutable BEFORE UPDATE ON history_records
BEGIN
    SELECT RAISE(ABORT, 'history_records rows are append-only');
END;
";

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "create_history_records",
    sql: V1,
}];

/// Pass this to [`Database::open`](crate::Database::open) to get the `history` tables.
pub const MODULE: SchemaModule = SchemaModule::new(OWNER, MIGRATIONS);

/// Reserve the next `seq` for `session_id`: 1 for the first event, then strictly increasing, never reused.
///
/// Call it inside the transaction that inserts the row, after the idempotency lookup decided to insert.
pub fn next_seq(tx: &Transaction<'_>, session_id: &str) -> Result<i64, DbError> {
    Ok(tx.query_row(
        "INSERT INTO history_seq (session_id, last_seq) VALUES (?1, 1)
         ON CONFLICT (session_id) DO UPDATE SET last_seq = last_seq + 1
         RETURNING last_seq",
        [session_id],
        |r| r.get(0),
    )?)
}
