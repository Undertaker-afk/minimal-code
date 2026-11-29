use rusqlite::{Connection, Transaction};

use crate::schema::{self, AppliedMigration, SchemaModule};
use crate::{DbError, FORMAT_VERSION};

/// `application_id` stamped into every minimal-code database ("mcdb").
pub(crate) const APPLICATION_ID: i32 = 0x6D63_6462;

const LEDGER_DDL: &str = "
CREATE TABLE IF NOT EXISTS mc_migrations (
    owner      TEXT    NOT NULL,
    version    INTEGER NOT NULL,
    name       TEXT    NOT NULL,
    checksum   INTEGER NOT NULL,
    applied_at INTEGER NOT NULL DEFAULT (strftime('%s','now')),
    PRIMARY KEY (owner, version)
) WITHOUT ROWID;";

/// Identify the file, stamp it if fresh, and apply every pending migration, all inside `tx`.
pub(crate) fn run(tx: &Transaction<'_>, path_hint: &std::path::Path, modules: &[SchemaModule]) -> Result<(), DbError> {
    let not_ours = |reason| DbError::NotMinimalCodeDatabase {
        path: path_hint.to_owned(),
        reason,
    };

    let app_id: i32 = tx.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let objects: i64 = tx.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
        [],
        |r| r.get(0),
    )?;

    if app_id == APPLICATION_ID {
        if version != FORMAT_VERSION {
            return Err(DbError::IncompatibleFormat {
                found: version,
                supported: FORMAT_VERSION,
            });
        }
    } else if app_id == 0 && version == 0 && objects == 0 {
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", FORMAT_VERSION)?;
    } else {
        return Err(not_ours("it was created by another application"));
    }

    tx.execute_batch(LEDGER_DDL)?;
    for module in modules {
        apply_module(tx, module)?;
    }
    Ok(())
}

/// Reclassify SQLite's "file is not a database" (garbage file) as a foreign-file error.
pub(crate) fn classify_open_error(e: DbError, path: &std::path::Path) -> DbError {
    match e {
        DbError::Sqlite(rusqlite::Error::SqliteFailure(f, _)) if f.code == rusqlite::ErrorCode::NotADatabase => {
            DbError::NotMinimalCodeDatabase {
                path: path.to_owned(),
                reason: "not a SQLite file",
            }
        }
        other => other,
    }
}

fn apply_module(tx: &Transaction<'_>, module: &SchemaModule) -> Result<(), DbError> {
    let owner = module.owner;
    let mismatch = |version, detail: String| DbError::MigrationMismatch {
        owner: owner.to_owned(),
        version,
        detail,
    };

    let mut stmt = tx.prepare("SELECT version, name, checksum FROM mc_migrations WHERE owner = ?1 ORDER BY version")?;
    let applied: Vec<(u32, String, i64)> = stmt
        .query_map([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    drop(stmt);

    if let Some(&(found, ..)) = applied.last()
        && found > module.latest_version()
    {
        return Err(DbError::SchemaTooNew {
            owner: owner.to_owned(),
            found,
            supported: module.latest_version(),
        });
    }
    for (idx, (version, name, sum)) in applied.iter().enumerate() {
        let expected = idx as u32 + 1;
        if *version != expected {
            return Err(mismatch(expected, format!("ledger skips to version {version}")));
        }
        let known = &module.migrations[idx];
        if known.name != name {
            return Err(mismatch(*version, format!("applied as `{name}`, now `{}`", known.name)));
        }
        if schema::checksum(known.sql) != *sum {
            return Err(mismatch(*version, "SQL changed after it was applied".into()));
        }
    }

    for m in &module.migrations[applied.len()..] {
        let fail = |source| DbError::MigrationFailed {
            owner: owner.to_owned(),
            version: m.version,
            name: m.name,
            source,
        };
        tx.execute_batch(m.sql).map_err(fail)?;
        tx.execute(
            "INSERT INTO mc_migrations (owner, version, name, checksum) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![owner, m.version, m.name, schema::checksum(m.sql)],
        )
        .map_err(fail)?;
    }
    Ok(())
}

pub(crate) fn applied(conn: &Connection) -> Result<Vec<AppliedMigration>, DbError> {
    let mut stmt =
        conn.prepare("SELECT owner, version, name, applied_at FROM mc_migrations ORDER BY owner, version")?;
    let rows = stmt.query_map([], |r| {
        Ok(AppliedMigration {
            owner: r.get(0)?,
            version: r.get(1)?,
            name: r.get(2)?,
            applied_at: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
