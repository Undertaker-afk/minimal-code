//! SQLite-backed [`HistoryStore`] adapter built on [`mc_db`].

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use mc_db::{
    Database, DbError, history,
    rusqlite::{self, OptionalExtension, Row, types::ToSqlOutput},
};
use mc_task_history::{
    Appended, AttemptId, Budget, Checks, Draft, Error, EventKey, HistoryRecord, HistoryStore, Order, Page, Phase,
    Query, RecordKind, Result, Role, Sandbox, Seq, SessionId, TaskId, TaskQuery, check_append, check_limit,
    prepare_draft,
};

const SELECT_COLUMNS: &str = "session_id, seq, event_key, task_id, attempt_id, recorded_at_ms, \
    kind, phase, role, title, model, provider, sandbox, branch, checks, \
    reserved_tokens, spent_tokens, reserved_usd_micros, spent_usd_micros, \
    transcript_ref, diff_ref, reason";

const SELECT_COLUMNS_H: &str = "h.session_id, h.seq, h.event_key, h.task_id, h.attempt_id, h.recorded_at_ms, \
    h.kind, h.phase, h.role, h.title, h.model, h.provider, h.sandbox, h.branch, h.checks, \
    h.reserved_tokens, h.spent_tokens, h.reserved_usd_micros, h.spent_usd_micros, \
    h.transcript_ref, h.diff_ref, h.reason";

/// Durable SQLite implementation of [`HistoryStore`] backed by `mc-db`'s `history` schema module.
#[derive(Clone, Debug)]
pub struct SqliteHistoryStore {
    db: Arc<Mutex<Database>>,
    capacity: Option<usize>,
}

impl SqliteHistoryStore {
    /// Opens (or creates) `minimal.db` at `path` with [`mc_db::history::MODULE`] migrated.
    pub fn open(path: impl AsRef<Path>) -> std::result::Result<Self, DbError> {
        let db = Database::open(path, &[history::MODULE])?;
        Ok(Self::from_database(Arc::new(Mutex::new(db))))
    }

    /// Opens an in-memory database with [`mc_db::history::MODULE`] migrated, for tests.
    pub fn open_in_memory() -> std::result::Result<Self, DbError> {
        let db = Database::open_in_memory(&[history::MODULE])?;
        Ok(Self::from_database(Arc::new(Mutex::new(db))))
    }

    /// Wraps an already-opened [`Database`] handle (which must include [`mc_db::history::MODULE`]).
    pub fn from_database(db: Arc<Mutex<Database>>) -> Self {
        Self { db, capacity: None }
    }

    /// Enforces a per-session row cap matching [`mc_task_history::MemoryHistory::with_capacity`].
    pub fn with_capacity(mut self, capacity: usize) -> Self {
        self.capacity = Some(capacity);
        self
    }

    /// Returns the underlying shared database handle.
    pub fn database(&self) -> &Arc<Mutex<Database>> {
        &self.db
    }

    fn lock(&self) -> MutexGuard<'_, Database> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}

enum TxError {
    History(Error),
}

impl From<DbError> for TxError {
    fn from(err: DbError) -> Self {
        Self::History(Error::Storage(err.to_string()))
    }
}

impl From<rusqlite::Error> for TxError {
    fn from(err: rusqlite::Error) -> Self {
        Self::History(Error::Storage(err.to_string()))
    }
}

impl From<Error> for TxError {
    fn from(err: Error) -> Self {
        Self::History(err)
    }
}

impl HistoryStore for SqliteHistoryStore {
    fn append(&mut self, session: &SessionId, draft: Draft) -> Result<Appended> {
        let draft = prepare_draft(draft)?;
        let capacity = self.capacity;
        let mut db = self.lock();
        db.transaction(|tx| -> std::result::Result<Appended, TxError> {
            let existing_sql =
                format!("SELECT {SELECT_COLUMNS} FROM history_records WHERE session_id = ?1 AND event_key = ?2");
            let existing = tx
                .query_row(
                    &existing_sql,
                    rusqlite::params![session.as_str(), draft.event_key.as_str()],
                    row_to_record,
                )
                .optional()?;

            if let Some(stored) = existing {
                if stored.same_payload(&draft) {
                    return Ok(Appended {
                        record: stored,
                        duplicate: true,
                    });
                }
                return Err(Error::IdempotencyConflict.into());
            }

            let latest_sql = format!(
                "SELECT {SELECT_COLUMNS} FROM history_records \
                 WHERE session_id = ?1 AND task_id = ?2 ORDER BY seq DESC LIMIT 1"
            );
            let latest = tx
                .query_row(
                    &latest_sql,
                    rusqlite::params![session.as_str(), draft.task_id.as_str()],
                    row_to_record,
                )
                .optional()?;

            check_append(latest.as_ref(), &draft)?;

            if let Some(max) = capacity {
                let count: i64 = tx.query_row(
                    "SELECT count(*) FROM history_records WHERE session_id = ?1",
                    [session.as_str()],
                    |r| r.get(0),
                )?;
                if count as usize >= max {
                    return Err(Error::Capacity { max }.into());
                }
            }

            let seq_raw = history::next_seq(tx, session.as_str())?;
            let seq = Seq::from_raw(seq_raw as u64).ok_or(Error::InvalidField {
                field: "seq",
                reason: "exceeds i64",
            })?;

            tx.execute(
                "INSERT INTO history_records (
                    session_id, seq, event_key, task_id, attempt_id, recorded_at_ms,
                    kind, phase, role, title, model, provider, sandbox, branch, checks,
                    reserved_tokens, spent_tokens, reserved_usd_micros, spent_usd_micros,
                    transcript_ref, diff_ref, reason
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                    ?16, ?17, ?18, ?19,
                    ?20, ?21, ?22
                )",
                rusqlite::params![
                    session.as_str(),
                    seq.get() as i64,
                    draft.event_key.as_str(),
                    draft.task_id.as_str(),
                    draft.attempt_id.as_str(),
                    draft.recorded_at_ms as i64,
                    draft.kind.as_str(),
                    draft.phase.as_str(),
                    draft.role.as_str(),
                    draft.title,
                    draft.model,
                    draft.provider,
                    draft.sandbox.as_str(),
                    draft.branch,
                    draft.checks.as_str(),
                    draft.budget.reserved_tokens as i64,
                    draft.budget.spent_tokens as i64,
                    draft.budget.reserved_usd_micros as i64,
                    draft.budget.spent_usd_micros as i64,
                    draft.transcript_ref,
                    draft.diff_ref,
                    draft.reason,
                ],
            )?;

            let record = HistoryRecord {
                session_id: session.clone(),
                seq,
                event_key: draft.event_key,
                task_id: draft.task_id,
                attempt_id: draft.attempt_id,
                recorded_at_ms: draft.recorded_at_ms,
                kind: draft.kind,
                phase: draft.phase,
                role: draft.role,
                title: draft.title,
                model: draft.model,
                provider: draft.provider,
                sandbox: draft.sandbox,
                branch: draft.branch,
                checks: draft.checks,
                budget: draft.budget,
                transcript_ref: draft.transcript_ref,
                diff_ref: draft.diff_ref,
                reason: draft.reason,
            };

            Ok(Appended {
                record,
                duplicate: false,
            })
        })
        .map_err(|TxError::History(err)| err)
    }

    fn query(&self, query: &Query) -> Result<Page> {
        check_limit(query.limit)?;
        if empty_filter(&query.phases) || empty_filter(&query.kinds) || empty_filter(&query.roles) {
            return Ok(empty_page(query.limit));
        }

        let mut sql = format!("SELECT {SELECT_COLUMNS} FROM history_records WHERE session_id = ?");
        let mut params: Vec<rusqlite::types::Value> = vec![query.session_id.as_str().to_owned().into()];

        if let Some(task_id) = &query.task_id {
            sql.push_str(" AND task_id = ?");
            params.push(task_id.as_str().to_owned().into());
        }
        if let Some(attempt_id) = &query.attempt_id {
            sql.push_str(" AND attempt_id = ?");
            params.push(attempt_id.as_str().to_owned().into());
        }
        push_in(&mut sql, &mut params, "phase", query.phases.as_deref(), |p| p.as_str());
        push_in(&mut sql, &mut params, "kind", query.kinds.as_deref(), |k| k.as_str());
        push_in(&mut sql, &mut params, "role", query.roles.as_deref(), |r| r.as_str());
        push_order_and_limit(&mut sql, &mut params, "seq", query.order, query.after, query.limit);

        let db = self.lock();
        run_paged_query(&db, &sql, &params, query.limit)
    }

    fn tasks(&self, query: &TaskQuery) -> Result<Page> {
        check_limit(query.limit)?;
        if empty_filter(&query.phases) || empty_filter(&query.roles) {
            return Ok(empty_page(query.limit));
        }

        let mut sql = format!(
            "WITH latest AS (
                SELECT session_id, MAX(seq) AS max_seq
                FROM history_records
                WHERE session_id = ?
                GROUP BY task_id
            )
            SELECT {SELECT_COLUMNS_H}
            FROM latest
            JOIN history_records h ON h.session_id = latest.session_id AND h.seq = latest.max_seq
            WHERE 1 = 1"
        );
        let mut params: Vec<rusqlite::types::Value> = vec![query.session_id.as_str().to_owned().into()];

        push_in(&mut sql, &mut params, "h.phase", query.phases.as_deref(), |p| {
            p.as_str()
        });
        push_in(&mut sql, &mut params, "h.role", query.roles.as_deref(), |r| r.as_str());
        push_order_and_limit(&mut sql, &mut params, "h.seq", query.order, query.after, query.limit);

        let db = self.lock();
        run_paged_query(&db, &sql, &params, query.limit)
    }

    fn get(&self, session: &SessionId, seq: Seq) -> Result<Option<HistoryRecord>> {
        let sql = format!("SELECT {SELECT_COLUMNS} FROM history_records WHERE session_id = ?1 AND seq = ?2");
        let db = self.lock();
        db.connection()
            .query_row(
                &sql,
                rusqlite::params![session.as_str(), seq.get() as i64],
                row_to_record,
            )
            .optional()
            .map_err(|e| Error::Storage(e.to_string()))
    }
}

fn empty_filter<T>(list: &Option<Vec<T>>) -> bool {
    matches!(list, Some(values) if values.is_empty())
}

fn empty_page(limit: u32) -> Page {
    Page {
        records: Vec::new(),
        applied_limit: limit,
        next_seq: None,
    }
}

fn push_in<T: Copy>(
    sql: &mut String,
    params: &mut Vec<rusqlite::types::Value>,
    column: &str,
    values: Option<&[T]>,
    as_str: fn(T) -> &'static str,
) {
    let Some(values) = values else {
        return;
    };
    sql.push_str(" AND ");
    sql.push_str(column);
    sql.push_str(" IN (");
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            sql.push_str(", ");
        }
        sql.push('?');
        params.push(as_str(*value).to_owned().into());
    }
    sql.push(')');
}

fn push_order_and_limit(
    sql: &mut String,
    params: &mut Vec<rusqlite::types::Value>,
    seq_col: &str,
    order: Order,
    after: Option<Seq>,
    limit: u32,
) {
    if let Some(after) = after {
        sql.push_str(" AND ");
        sql.push_str(seq_col);
        match order {
            Order::SeqAsc => sql.push_str(" > ?"),
            Order::SeqDesc => sql.push_str(" < ?"),
        }
        params.push((after.get() as i64).into());
    }
    sql.push_str(" ORDER BY ");
    sql.push_str(seq_col);
    match order {
        Order::SeqAsc => sql.push_str(" ASC"),
        Order::SeqDesc => sql.push_str(" DESC"),
    }
    sql.push_str(" LIMIT ?");
    params.push((i64::from(limit) + 1).into());
}

fn run_paged_query(db: &Database, sql: &str, params: &[rusqlite::types::Value], limit: u32) -> Result<Page> {
    let mut stmt = db
        .connection()
        .prepare(sql)
        .map_err(|e| Error::Storage(e.to_string()))?;
    let mut rows = stmt
        .query_map(
            rusqlite::params_from_iter(params.iter().map(ToSqlOutput::from)),
            row_to_record,
        )
        .map_err(|e| Error::Storage(e.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| Error::Storage(e.to_string()))?;

    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next_seq = if more { rows.last().map(|r| r.seq) } else { None };
    Ok(Page {
        records: rows,
        applied_limit: limit,
        next_seq,
    })
}

fn row_to_record(row: &Row<'_>) -> rusqlite::Result<HistoryRecord> {
    let session_raw: String = row.get(0)?;
    let seq_raw: i64 = row.get(1)?;
    let event_key_raw: String = row.get(2)?;
    let task_id_raw: String = row.get(3)?;
    let attempt_id_raw: String = row.get(4)?;
    let recorded_at_ms_raw: i64 = row.get(5)?;
    let kind_raw: String = row.get(6)?;
    let phase_raw: String = row.get(7)?;
    let role_raw: String = row.get(8)?;
    let title: String = row.get(9)?;
    let model: Option<String> = row.get(10)?;
    let provider: Option<String> = row.get(11)?;
    let sandbox_raw: String = row.get(12)?;
    let branch: Option<String> = row.get(13)?;
    let checks_raw: String = row.get(14)?;
    let reserved_tokens: i64 = row.get(15)?;
    let spent_tokens: i64 = row.get(16)?;
    let reserved_usd_micros: i64 = row.get(17)?;
    let spent_usd_micros: i64 = row.get(18)?;
    let transcript_ref: Option<String> = row.get(19)?;
    let diff_ref: Option<String> = row.get(20)?;
    let reason: Option<String> = row.get(21)?;

    let conv = |col: usize, msg: String| {
        rusqlite::Error::FromSqlConversionFailure(
            col,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, msg)),
        )
    };

    let session_id = SessionId::new(session_raw).map_err(|e| conv(0, e.to_string()))?;
    let seq_u64 = u64::try_from(seq_raw).map_err(|e| conv(1, e.to_string()))?;
    let seq = Seq::from_raw(seq_u64).ok_or_else(|| conv(1, "invalid seq".into()))?;
    let event_key = EventKey::new(event_key_raw).map_err(|e| conv(2, e.to_string()))?;
    let task_id = TaskId::new(task_id_raw).map_err(|e| conv(3, e.to_string()))?;
    let attempt_id = AttemptId::new(attempt_id_raw).map_err(|e| conv(4, e.to_string()))?;
    let recorded_at_ms = u64::try_from(recorded_at_ms_raw).map_err(|e| conv(5, e.to_string()))?;

    let kind = RecordKind::parse(&kind_raw).ok_or_else(|| conv(6, format!("unknown kind {kind_raw}")))?;
    let phase = Phase::parse(&phase_raw).ok_or_else(|| conv(7, format!("unknown phase {phase_raw}")))?;
    let role = Role::parse(&role_raw).ok_or_else(|| conv(8, format!("unknown role {role_raw}")))?;
    let sandbox = Sandbox::parse(&sandbox_raw).ok_or_else(|| conv(12, format!("unknown sandbox {sandbox_raw}")))?;
    let checks = Checks::parse(&checks_raw).ok_or_else(|| conv(14, format!("unknown checks {checks_raw}")))?;

    let budget = Budget {
        reserved_tokens: u64::try_from(reserved_tokens).map_err(|e| conv(15, e.to_string()))?,
        spent_tokens: u64::try_from(spent_tokens).map_err(|e| conv(16, e.to_string()))?,
        reserved_usd_micros: u64::try_from(reserved_usd_micros).map_err(|e| conv(17, e.to_string()))?,
        spent_usd_micros: u64::try_from(spent_usd_micros).map_err(|e| conv(18, e.to_string()))?,
    };

    Ok(HistoryRecord {
        session_id,
        seq,
        event_key,
        task_id,
        attempt_id,
        recorded_at_ms,
        kind,
        phase,
        role,
        title,
        model,
        provider,
        sandbox,
        branch,
        checks,
        budget,
        transcript_ref,
        diff_ref,
        reason,
    })
}
