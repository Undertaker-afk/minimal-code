//! The minimal-code state database (`minimal.db`, PLAN §23.3): bundled SQLite, an explicit path, versioned
//! transactional migrations and atomic transactions.
//!
//! # Opening
//!
//! ```no_run
//! use mc_db::{Database, Migration, SchemaModule};
//!
//! const MIGRATIONS: &[Migration] = &[Migration {
//!     version: 1,
//!     name: "create_events",
//!     sql: "CREATE TABLE history_events (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
//! }];
//! const HISTORY: SchemaModule = SchemaModule::new("history", MIGRATIONS);
//!
//! # fn main() -> Result<(), mc_db::DbError> {
//! let mut db = Database::open("/data/minimal-code/minimal.db", &[HISTORY])?;
//! db.transaction(|tx| -> Result<(), mc_db::DbError> {
//!     tx.execute("INSERT INTO history_events (body) VALUES (?1)", ["hello"])?;
//!     Ok(())
//! })?;
//! # Ok(()) }
//! ```
//!
//! The path is always explicit: path resolution (OS data roots, test/portable roots) belongs to the
//! caller, so tests pass a temp dir and the CLI/TUI/GPUI share one resolver. Missing parent directories
//! are created.
//!
//! # Schema ownership and extension
//!
//! * Every crate that stores data owns exactly one [`SchemaModule`] with a unique lowercase `owner`
//!   (`settings`, `reviews`, ...). `mc-db` runs whatever modules it is given; the only module it ships
//!   is the opt-in [`history`] module (owner `history`, table `history_records`), whose DDL is owned here
//!   because the history crate must not contain SQL. The foundation itself creates only `mc_migrations`.
//! * An owner names all of its tables, indexes, triggers and views `<owner>` or `<owner>_*`. The prefix `mc_`
//!   is reserved for `mc-db` (`mc_migrations`, the ledger). Never touch another owner's objects; read
//!   across owners through that owner's crate API, or at most reference its tables with a foreign key
//!   (list the referenced module first when opening).
//! * To change a schema, **append** a [`Migration`] with the next version. Applied migrations are
//!   immutable: editing, renaming or removing one makes [`Database::open`] fail with
//!   [`DbError::MigrationMismatch`]. Versions are per owner, contiguous from 1.
//! * Opening applies all pending migrations of all listed owners in **one** `BEGIN IMMEDIATE` transaction:
//!   either everything is applied or nothing is (SQLite DDL is transactional), and concurrent openers
//!   serialize on the write lock.
//! * A database newer than the binary is refused: [`DbError::SchemaTooNew`] (an owner's version) or
//!   [`DbError::IncompatibleFormat`] (the container format, `PRAGMA user_version`). Rows of owners the
//!   binary does not list are left alone, so a small binary can open a database a bigger one created.
//! * The container is stamped with `application_id = "mcdb"`; foreign SQLite files and non-SQLite
//!   files are rejected untouched with [`DbError::NotMinimalCodeDatabase`].
//!
//! # Transactions
//!
//! [`Database::transaction`] runs a closure in a `BEGIN IMMEDIATE` transaction: `Ok` commits, `Err` or a
//! panic rolls everything back. All writes that must be visible together (for example a history
//! event plus the index rows derived from it) belong in one closure. Use `tx.savepoint()` for nested
//! all-or-nothing steps. [`Database::connection`] gives read access outside a transaction.
//!
//! # Connection settings
//!
//! Foreign keys on, 5 s busy timeout, and for files WAL with `synchronous=FULL` (a committed
//! transaction survives power loss). Keep the file and its `-wal`/`-shm` sidecars on one local
//! filesystem. A `Database` is `Send` but not `Sync`; give each thread its own handle or wrap one in a mutex.

mod db;
mod error;
pub mod history;
mod migrate;
mod schema;

pub use db::Database;
pub use error::DbError;
pub use schema::{AppliedMigration, Migration, SchemaModule};

/// Re-exported so owner crates use the exact `rusqlite` this crate was built with.
pub use rusqlite;

/// Version of the container format (`PRAGMA user_version`): the ledger layout and identity stamp. It changes
/// only if `mc-db` itself needs an incompatible change; table schemas are versioned by their owners.
pub const FORMAT_VERSION: u32 = 1;
