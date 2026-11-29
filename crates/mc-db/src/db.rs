use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::DbError;
use crate::migrate;
use crate::schema::{self, AppliedMigration, SchemaModule};

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// An open, fully migrated minimal-code database.
#[derive(Debug)]
pub struct Database {
    conn: Connection,
    path: Option<PathBuf>,
}

impl Database {
    /// Open (creating if needed) the database at `path` and migrate it to the latest version of every module.
    pub fn open(path: impl AsRef<Path>, modules: &[SchemaModule]) -> Result<Self, DbError> {
        let path = path.as_ref();
        let bad = |reason| DbError::InvalidPath {
            path: path.to_owned(),
            reason,
        };
        if path.as_os_str().is_empty() {
            return Err(bad("empty path"));
        }
        if path == Path::new(":memory:") {
            return Err(bad("use Database::open_in_memory"));
        }
        schema::validate(modules)?;

        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|source| DbError::Io {
                path: parent.to_owned(),
                source,
            })?;
        }
        // No SQLITE_OPEN_URI: the path is always a file name, never a `file:` URI.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        let mut db = Self {
            conn,
            path: Some(path.to_owned()),
        };
        db.initialize(modules)
            .map_err(|e| migrate::classify_open_error(e, path))?;
        // WAL only after the identity check passed, so a foreign database is never altered.
        // Filesystems without shared memory answer "delete"; the database still works.
        db.conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
        db.conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(db)
    }

    /// A private in-memory database, for tests. Same migration behaviour as [`Database::open`].
    pub fn open_in_memory(modules: &[SchemaModule]) -> Result<Self, DbError> {
        schema::validate(modules)?;
        let mut db = Self {
            conn: Connection::open_in_memory()?,
            path: None,
        };
        db.initialize(modules)?;
        Ok(db)
    }

    fn initialize(&mut self, modules: &[SchemaModule]) -> Result<(), DbError> {
        self.conn.busy_timeout(BUSY_TIMEOUT)?;
        self.conn.pragma_update(None, "foreign_keys", true)?;
        let hint = self.path.clone().unwrap_or_else(|| PathBuf::from(":memory:"));
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        migrate::run(&tx, &hint, modules)?;
        tx.commit()?;
        Ok(())
    }

    /// Run `f` atomically in a `BEGIN IMMEDIATE` transaction. `Ok` commits; `Err` or panic rolls back.
    ///
    /// The error type only needs `From<DbError>`, so owner crates use their own error enums.
    /// Do not hold the transaction across slow work (network, model calls): it blocks other writers.
    pub fn transaction<T, E>(&mut self, f: impl FnOnce(&mut Transaction<'_>) -> Result<T, E>) -> Result<T, E>
    where
        E: From<DbError>,
    {
        let mut tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| E::from(e.into()))?;
        let value = f(&mut tx)?; // on Err (or unwind) `tx` drops and rolls back
        tx.commit().map_err(|e| E::from(e.into()))?;
        Ok(value)
    }

    /// The raw connection, for reads and single-statement writes. Writes that must be atomic with
    /// other writes go through [`Database::transaction`].
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Where the database lives; `None` for in-memory.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The migration ledger, ordered by owner then version (includes owners this binary did not list).
    pub fn applied_migrations(&self) -> Result<Vec<AppliedMigration>, DbError> {
        migrate::applied(&self.conn)
    }

    /// Close explicitly to observe errors; dropping also closes.
    pub fn close(self) -> Result<(), DbError> {
        self.conn.close().map_err(|(_, e)| e.into())
    }
}
