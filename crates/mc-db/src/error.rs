use std::path::PathBuf;

/// Everything `mc-db` can fail with. Callers match on the variant; the `Display` text is for humans.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DbError {
    /// The path is unusable as a database location (empty, or SQLite's special `:memory:` name).
    #[error("invalid database path {path:?}: {reason}")]
    InvalidPath { path: PathBuf, reason: &'static str },

    /// Creating the database's parent directory failed.
    #[error("cannot create directory {path:?}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// The file exists but is not a minimal-code database (not SQLite at all, or a SQLite file that
    /// another application created). `mc-db` never modifies such a file.
    #[error("{path:?} is not a minimal-code database ({reason})")]
    NotMinimalCodeDatabase { path: PathBuf, reason: &'static str },

    /// The database uses a different container format than this build understands (`PRAGMA
    /// user_version`). Newer file, older binary.
    #[error("database format {found} is not supported by this build (supports {supported})")]
    IncompatibleFormat { found: u32, supported: u32 },

    /// A schema owner has applied migrations newer than this build knows: the database was written by
    /// a newer version of that crate. Refusing to open avoids running old code against a new schema.
    #[error("schema `{owner}` is at version {found} but this build only knows up to {supported}")]
    SchemaTooNew { owner: String, found: u32, supported: u32 },

    /// An applied migration no longer matches the compiled-in one (renamed, edited, or the recorded
    /// history is not the contiguous run `1..=n`). Applied migrations are immutable.
    #[error("schema `{owner}` migration {version} does not match the applied history: {detail}")]
    MigrationMismatch {
        owner: String,
        version: u32,
        detail: String,
    },

    /// A pending migration failed. The whole open was rolled back: no migration of any owner is applied.
    #[error("schema `{owner}` migration {version} (`{name}`) failed: {source}")]
    MigrationFailed {
        owner: String,
        version: u32,
        name: &'static str,
        #[source]
        source: rusqlite::Error,
    },

    /// A [`SchemaModule`](crate::SchemaModule) is malformed. This is a programming error in the
    /// owning crate and is caught before the database file is touched.
    #[error("invalid schema module `{owner}`: {reason}")]
    InvalidModule { owner: String, reason: String },

    /// Any other SQLite failure.
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

impl DbError {
    /// True when another connection holds a lock and the busy timeout elapsed; the operation can be retried.
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            DbError::Sqlite(rusqlite::Error::SqliteFailure(e, _))
                if matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }
}
