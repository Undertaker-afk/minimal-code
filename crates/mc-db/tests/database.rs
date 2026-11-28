use mc_db::rusqlite::{self, Connection};
use mc_db::{Database, DbError, FORMAT_VERSION, Migration, SchemaModule};
use tempfile::TempDir;

const NOTES_V1: &[Migration] = &[Migration {
    version: 1,
    name: "create_notes",
    sql: "CREATE TABLE notes_item (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
}];
const NOTES_V2: &[Migration] = &[
    NOTES_V1[0],
    Migration {
        version: 2,
        name: "add_pinned",
        sql: "ALTER TABLE notes_item ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;",
    },
];
const NOTES_EDITED: &[Migration] = &[Migration {
    version: 1,
    name: "create_notes",
    sql: "CREATE TABLE notes_item (id INTEGER PRIMARY KEY, body TEXT);",
}];
const TAGS_V1: &[Migration] = &[Migration {
    version: 1,
    name: "create_tags",
    sql: "CREATE TABLE tags_tag (id INTEGER PRIMARY KEY, note_id INTEGER NOT NULL REFERENCES notes_item(id), label TEXT NOT NULL);",
}];
const BROKEN_V2: &[Migration] = &[
    TAGS_V1[0],
    Migration {
        version: 2,
        name: "bad",
        sql: "CREATE TABLE tags_extra (id INTEGER); THIS IS NOT SQL;",
    },
];

const NOTES1: SchemaModule = SchemaModule::new("notes", NOTES_V1);
const NOTES2: SchemaModule = SchemaModule::new("notes", NOTES_V2);
const TAGS1: SchemaModule = SchemaModule::new("tags", TAGS_V1);

fn db_path(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("state").join("minimal.db")
}

fn table_exists(db: &Database, name: &str) -> bool {
    db.connection()
        .query_row("SELECT count(*) FROM sqlite_master WHERE name = ?1", [name], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
        == 1
}

#[test]
fn fresh_open_creates_parents_applies_migrations_and_stamps() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let db = Database::open(&path, &[NOTES2]).unwrap();
    assert_eq!(db.path(), Some(path.as_path()));
    assert!(table_exists(&db, "notes_item"));
    assert!(table_exists(&db, "mc_migrations"));
    let ledger = db.applied_migrations().unwrap();
    assert_eq!(
        ledger.iter().map(|m| (m.owner.as_str(), m.version)).collect::<Vec<_>>(),
        [("notes", 1), ("notes", 2)]
    );
    let (app, ver): (i32, u32) = db
        .connection()
        .query_row(
            "SELECT (SELECT application_id FROM pragma_application_id), (SELECT user_version FROM pragma_user_version)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(app, 0x6D63_6462);
    assert_eq!(ver, FORMAT_VERSION);
    let (fk, journal): (i64, String) = (
        db.connection()
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap(),
        db.connection()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap(),
    );
    assert_eq!(fk, 1);
    assert_eq!(journal, "wal");
}

#[test]
fn reopen_keeps_data_and_does_not_reapply() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let mut db = Database::open(&path, &[NOTES1]).unwrap();
    db.transaction(|tx| -> Result<(), DbError> {
        tx.execute("INSERT INTO notes_item (body) VALUES ('kept')", [])?;
        Ok(())
    })
    .unwrap();
    let first = db.applied_migrations().unwrap();
    db.close().unwrap();

    let db = Database::open(&path, &[NOTES1]).unwrap();
    let body: String = db
        .connection()
        .query_row("SELECT body FROM notes_item", [], |r| r.get(0))
        .unwrap();
    assert_eq!(body, "kept");
    assert_eq!(
        db.applied_migrations().unwrap(),
        first,
        "ledger rows are not rewritten on reopen"
    );
}

#[test]
fn reopen_with_newer_module_applies_only_pending_migrations() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let mut db = Database::open(&path, &[NOTES1]).unwrap();
    db.transaction(|tx| -> Result<(), DbError> {
        tx.execute("INSERT INTO notes_item (body) VALUES ('old row')", [])?;
        Ok(())
    })
    .unwrap();
    drop(db);

    let db = Database::open(&path, &[NOTES2]).unwrap();
    let pinned: i64 = db
        .connection()
        .query_row("SELECT pinned FROM notes_item", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pinned, 0);
    assert_eq!(db.applied_migrations().unwrap().len(), 2);
}

#[test]
fn database_newer_than_binary_is_refused_untouched() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Database::open(&path, &[NOTES2]).unwrap());

    match Database::open(&path, &[NOTES1]).unwrap_err() {
        DbError::SchemaTooNew {
            owner,
            found,
            supported,
        } => {
            assert_eq!((owner.as_str(), found, supported), ("notes", 2, 1));
        }
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
    // Still intact for the newer binary.
    assert_eq!(
        Database::open(&path, &[NOTES2])
            .unwrap()
            .applied_migrations()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn newer_container_format_is_incompatible() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Database::open(&path, &[NOTES1]).unwrap());
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", FORMAT_VERSION + 1)
        .unwrap();

    match Database::open(&path, &[NOTES1]).unwrap_err() {
        DbError::IncompatibleFormat { found, supported } => {
            assert_eq!((found, supported), (FORMAT_VERSION + 1, FORMAT_VERSION))
        }
        other => panic!("expected IncompatibleFormat, got {other:?}"),
    }
}

#[test]
fn edited_or_renamed_applied_migration_is_a_mismatch() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Database::open(&path, &[NOTES1]).unwrap());

    let edited = SchemaModule::new("notes", NOTES_EDITED);
    assert!(matches!(
        Database::open(&path, &[edited]).unwrap_err(),
        DbError::MigrationMismatch { version: 1, .. }
    ));

    const RENAMED: &[Migration] = &[Migration {
        version: 1,
        name: "other_name",
        sql: NOTES_V1[0].sql,
    }];
    assert!(matches!(
        Database::open(&path, &[SchemaModule::new("notes", RENAMED)]).unwrap_err(),
        DbError::MigrationMismatch { version: 1, .. }
    ));
}

#[test]
fn line_ending_differences_do_not_count_as_edits() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    const LF: &[Migration] = &[Migration {
        version: 1,
        name: "t",
        sql: "CREATE TABLE crlf_a (\n  id INTEGER\n);",
    }];
    const CRLF: &[Migration] = &[Migration {
        version: 1,
        name: "t",
        sql: "CREATE TABLE crlf_a (\r\n  id INTEGER\r\n);",
    }];
    drop(Database::open(&path, &[SchemaModule::new("crlf", LF)]).unwrap());
    Database::open(&path, &[SchemaModule::new("crlf", CRLF)]).unwrap();
}

#[test]
fn foreign_sqlite_database_is_rejected_and_left_alone() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("other.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE theirs (x); INSERT INTO theirs VALUES (1);")
        .unwrap();

    assert!(matches!(
        Database::open(&path, &[NOTES1]).unwrap_err(),
        DbError::NotMinimalCodeDatabase { .. }
    ));
    let conn = Connection::open(&path).unwrap();
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(names, ["theirs"], "no ledger or stamp written");
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_ne!(mode, "wal", "foreign file not switched to WAL");
}

#[test]
fn non_sqlite_file_is_rejected_and_left_alone() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("junk.db");
    let junk = b"this is definitely not a sqlite database file, just text padding it past the header size.......";
    std::fs::write(&path, junk).unwrap();

    let err = Database::open(&path, &[NOTES1]).unwrap_err();
    assert!(matches!(err, DbError::NotMinimalCodeDatabase { .. }), "{err:?}");
    assert_eq!(std::fs::read(&path).unwrap(), junk);
}

#[test]
fn failed_migration_rolls_back_every_owner() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    drop(Database::open(&path, &[NOTES1]).unwrap());

    let err = Database::open(&path, &[NOTES2, SchemaModule::new("tags", BROKEN_V2)]).unwrap_err();
    assert!(
        matches!(err, DbError::MigrationFailed { ref owner, version: 2, .. } if owner == "tags"),
        "{err:?}"
    );

    let db = Database::open(&path, &[NOTES1]).unwrap();
    assert!(!table_exists(&db, "tags_tag"), "tags v1 rolled back with its failed v2");
    assert!(!table_exists(&db, "tags_extra"));
    assert_eq!(db.applied_migrations().unwrap().len(), 1, "notes v2 rolled back too");
}

#[test]
fn unlisted_owners_are_left_alone_and_cross_owner_foreign_keys_work() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let mut db = Database::open(&path, &[NOTES1, TAGS1]).unwrap();
    db.transaction(|tx| -> Result<(), DbError> {
        tx.execute("INSERT INTO notes_item (id, body) VALUES (1, 'n')", [])?;
        tx.execute("INSERT INTO tags_tag (note_id, label) VALUES (1, 'x')", [])?;
        Ok(())
    })
    .unwrap();
    let orphan = db.transaction(|tx| -> Result<(), DbError> {
        tx.execute("INSERT INTO tags_tag (note_id, label) VALUES (99, 'x')", [])?;
        Ok(())
    });
    assert!(matches!(orphan, Err(DbError::Sqlite(_))), "foreign keys are enforced");
    drop(db);

    let db = Database::open(&path, &[NOTES1]).unwrap();
    let owners: Vec<_> = db.applied_migrations().unwrap().into_iter().map(|m| m.owner).collect();
    assert_eq!(owners, ["notes", "tags"]);
}

#[test]
fn malformed_modules_are_rejected_before_touching_the_file() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    const GAP: &[Migration] = &[Migration {
        version: 2,
        name: "x",
        sql: "SELECT 1;",
    }];
    for module in [
        SchemaModule::new("Bad-Name", NOTES_V1),
        SchemaModule::new("mc", NOTES_V1),
        SchemaModule::new("notes", GAP),
    ] {
        assert!(
            matches!(
                Database::open(&path, &[module]).unwrap_err(),
                DbError::InvalidModule { .. }
            ),
            "{module:?}"
        );
    }
    assert!(matches!(
        Database::open(&path, &[NOTES1, NOTES1]).unwrap_err(),
        DbError::InvalidModule { .. }
    ));
    assert!(!path.exists());
}

#[test]
fn invalid_paths_are_rejected() {
    assert!(matches!(
        Database::open("", &[]).unwrap_err(),
        DbError::InvalidPath { .. }
    ));
    assert!(matches!(
        Database::open(":memory:", &[]).unwrap_err(),
        DbError::InvalidPath { .. }
    ));
}

#[test]
fn transaction_commits_on_ok_and_rolls_back_on_error() {
    let mut db = Database::open_in_memory(&[NOTES1]).unwrap();
    let count = |db: &Database| -> i64 {
        db.connection()
            .query_row("SELECT count(*) FROM notes_item", [], |r| r.get(0))
            .unwrap()
    };

    let committed = db
        .transaction(|tx| -> Result<i64, DbError> {
            tx.execute("INSERT INTO notes_item (body) VALUES ('a')", [])?;
            tx.execute("INSERT INTO notes_item (body) VALUES ('b')", [])?;
            Ok(tx.last_insert_rowid())
        })
        .unwrap();
    assert_eq!(committed, 2);
    assert_eq!(count(&db), 2);

    #[derive(Debug)]
    #[allow(dead_code)]
    enum MyError {
        Db(DbError),
        Rejected,
    }
    impl From<DbError> for MyError {
        fn from(e: DbError) -> Self {
            MyError::Db(e)
        }
    }
    let result = db.transaction(|tx| -> Result<(), MyError> {
        tx.execute("INSERT INTO notes_item (body) VALUES ('c')", [])
            .map_err(DbError::from)?;
        Err(MyError::Rejected)
    });
    assert!(matches!(result, Err(MyError::Rejected)));
    assert_eq!(count(&db), 2, "partial write discarded");

    let constraint = db.transaction(|tx| -> Result<(), DbError> {
        tx.execute("INSERT INTO notes_item (body) VALUES ('d')", [])?;
        tx.execute("INSERT INTO notes_item (body) VALUES (NULL)", [])?;
        Ok(())
    });
    assert!(constraint.is_err());
    assert_eq!(count(&db), 2, "earlier statement rolled back with the failing one");
}

#[test]
fn transaction_rolls_back_on_panic_and_savepoints_nest() {
    let mut db = Database::open_in_memory(&[NOTES1]).unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = db.transaction(|tx| -> Result<(), DbError> {
            tx.execute("INSERT INTO notes_item (body) VALUES ('p')", [])?;
            panic!("boom");
        });
    }));
    assert!(panicked.is_err());
    let count: i64 = db
        .connection()
        .query_row("SELECT count(*) FROM notes_item", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);

    db.transaction(|tx| -> Result<(), DbError> {
        tx.execute("INSERT INTO notes_item (body) VALUES ('outer')", [])?;
        let sp = tx.savepoint_with_name("step")?;
        sp.execute("INSERT INTO notes_item (body) VALUES ('inner')", [])?;
        drop(sp); // rolled back
        Ok(())
    })
    .unwrap();
    let bodies: Vec<String> = db
        .connection()
        .prepare("SELECT body FROM notes_item")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(bodies, ["outer"]);
}

#[test]
fn second_writer_sees_busy_while_a_transaction_is_open() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let mut a = Database::open(&path, &[NOTES1]).unwrap();
    let raw = Connection::open(&path).unwrap();
    raw.busy_timeout(std::time::Duration::from_millis(10)).unwrap();
    a.transaction(|_| -> Result<(), DbError> {
        let err: DbError = raw
            .execute("INSERT INTO notes_item (body) VALUES ('x')", [])
            .unwrap_err()
            .into();
        assert!(err.is_busy());
        Ok(())
    })
    .unwrap();
}

#[test]
fn fts5_is_available() {
    let db = Database::open_in_memory(&[]).unwrap();
    db.connection()
        .execute_batch("CREATE VIRTUAL TABLE t USING fts5(body); INSERT INTO t VALUES ('minimal code agent');")
        .unwrap();
    let hits: i64 = db
        .connection()
        .query_row("SELECT count(*) FROM t WHERE t MATCH 'agent'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(hits, 1);
}

mod history_schema {
    use super::*;
    use mc_db::history;

    const INSERT: &str = "INSERT INTO history_records (session_id, seq, event_key, task_id, attempt_id, recorded_at_ms, kind, phase, role, title,
        sandbox, checks, reserved_tokens, spent_tokens, reserved_usd_micros, spent_usd_micros)
        VALUES (?1, ?2, ?3, 't', 'a', 1, ?4, 'running', 'implement', 'title', 'off', 'none', 0, 0, 0, 0)";

    fn insert(tx: &rusqlite::Transaction<'_>, session: &str, key: &str, kind: &str) -> Result<i64, DbError> {
        let seq = history::next_seq(tx, session)?;
        tx.execute(INSERT, rusqlite::params![session, seq, key, kind])?;
        Ok(seq)
    }

    #[test]
    fn seq_is_per_session_strictly_increasing_and_never_reused() {
        let mut db = Database::open_in_memory(&[history::MODULE]).unwrap();
        let seqs = db
            .transaction(|tx| -> Result<Vec<i64>, DbError> {
                Ok(vec![
                    insert(tx, "s1", "a", "usage")?,
                    insert(tx, "s1", "b", "usage")?,
                    insert(tx, "s2", "a", "usage")?,
                ])
            })
            .unwrap();
        assert_eq!(seqs, [1, 2, 1]);

        // Pruning the newest row must not hand its seq out again.
        db.connection()
            .execute("DELETE FROM history_records WHERE session_id = 's1' AND seq = 2", [])
            .unwrap();
        let next = db.transaction(|tx| insert(tx, "s1", "c", "usage")).unwrap();
        assert_eq!(next, 3);
    }

    #[test]
    fn a_rolled_back_insert_does_not_consume_a_seq() {
        let mut db = Database::open_in_memory(&[history::MODULE]).unwrap();
        let failed = db.transaction(|tx| -> Result<(), DbError> {
            insert(tx, "s", "a", "usage")?;
            insert(tx, "s", "b", "not-a-kind")?;
            Ok(())
        });
        assert!(failed.is_err());
        assert_eq!(db.transaction(|tx| insert(tx, "s", "a", "usage")).unwrap(), 1);
    }

    #[test]
    fn event_key_is_unique_per_session_only() {
        let mut db = Database::open_in_memory(&[history::MODULE]).unwrap();
        db.transaction(|tx| -> Result<(), DbError> {
            insert(tx, "s1", "k", "usage")?;
            insert(tx, "s2", "k", "usage")?;
            Ok(())
        })
        .unwrap();
        assert!(db.transaction(|tx| insert(tx, "s1", "k", "annotation")).is_err());
    }

    #[test]
    fn rows_are_append_only_and_enums_are_checked() {
        let mut db = Database::open_in_memory(&[history::MODULE]).unwrap();
        db.transaction(|tx| insert(tx, "s", "a", "transition")).unwrap();
        let update = db
            .connection()
            .execute("UPDATE history_records SET title = 'x'", [])
            .unwrap_err();
        assert!(update.to_string().contains("append-only"), "{update}");
        let bad_phase = db
            .connection()
            .execute("INSERT INTO history_seq VALUES ('z', 1)", [])
            .and_then(|_| {
                db.connection().execute(
                    &INSERT.replace("'running'", "'paused'"),
                    rusqlite::params!["z", 1, "k", "usage"],
                )
            });
        assert!(bad_phase.is_err());
        let bad_seq = db
            .connection()
            .execute(INSERT, rusqlite::params!["z", 0, "k2", "usage"]);
        assert!(bad_seq.is_err());
    }

    #[test]
    fn reopen_continues_the_sequence() {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir);
        let mut db = Database::open(&path, &[history::MODULE]).unwrap();
        db.transaction(|tx| insert(tx, "s", "a", "usage")).unwrap();
        drop(db);
        let mut db = Database::open(&path, &[history::MODULE]).unwrap();
        assert_eq!(db.transaction(|tx| insert(tx, "s", "b", "usage")).unwrap(), 2);
    }
}
