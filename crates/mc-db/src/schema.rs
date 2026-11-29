//! Schema ownership. See the crate docs for the rules each owner follows.

use crate::DbError;

/// One forward-only schema step: a batch of SQL run inside the open transaction.
///
/// The SQL must not contain `BEGIN`/`COMMIT`, `PRAGMA foreign_keys`, `VACUUM` or other statements that
/// cannot run inside a transaction. Once released a migration is immutable: fix mistakes with a new one.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// 1-based and contiguous within its module.
    pub version: u32,
    /// Short label stored with the applied row, e.g. `"create_events"`.
    pub name: &'static str,
    pub sql: &'static str,
}

/// The migrations of one schema owner (normally one crate), e.g. `history`.
///
/// Each owner has its own independent version counter, so crates evolve their tables without
/// coordinating release numbers. Pass the modules a binary uses to [`Database::open`](crate::Database::open);
/// list a module after any module whose tables it references with foreign keys.
#[derive(Debug, Clone, Copy)]
pub struct SchemaModule {
    pub owner: &'static str,
    pub migrations: &'static [Migration],
}

impl SchemaModule {
    pub const fn new(owner: &'static str, migrations: &'static [Migration]) -> Self {
        Self { owner, migrations }
    }

    /// The version a fully migrated database has for this owner.
    pub fn latest_version(&self) -> u32 {
        self.migrations.len() as u32
    }
}

/// A row of the applied-migration ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedMigration {
    pub owner: String,
    pub version: u32,
    pub name: String,
    /// Unix seconds when the migration was applied.
    pub applied_at: i64,
}

/// Owner name reserved for tables `mc-db` itself creates (`mc_*`).
pub(crate) const RESERVED_OWNER: &str = "mc";

pub(crate) fn validate(modules: &[SchemaModule]) -> Result<(), DbError> {
    let bad = |owner: &str, reason: String| DbError::InvalidModule {
        owner: owner.to_owned(),
        reason,
    };
    for (i, m) in modules.iter().enumerate() {
        let valid_name = m.owner.len() <= 32
            && m.owner.starts_with(|c: char| c.is_ascii_lowercase())
            && m.owner
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid_name {
            return Err(bad(m.owner, "owner must match [a-z][a-z0-9_]{0,31}".into()));
        }
        if m.owner == RESERVED_OWNER {
            return Err(bad(m.owner, format!("`{RESERVED_OWNER}` is reserved for mc-db")));
        }
        if modules[..i].iter().any(|o| o.owner == m.owner) {
            return Err(bad(m.owner, "listed more than once".into()));
        }
        for (idx, mig) in m.migrations.iter().enumerate() {
            let expected = idx as u32 + 1;
            if mig.version != expected {
                return Err(bad(
                    m.owner,
                    format!(
                        "migration at position {idx} has version {}, expected {expected}",
                        mig.version
                    ),
                ));
            }
            if mig.name.is_empty() || mig.sql.trim().is_empty() {
                return Err(bad(
                    m.owner,
                    format!("migration {expected} needs a name and non-empty SQL"),
                ));
            }
        }
    }
    Ok(())
}

/// FNV-1a 64 over the SQL with `\r` removed, so CRLF checkouts of the same source hash identically.
pub(crate) fn checksum(sql: &str) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in sql.bytes().filter(|&b| b != b'\r') {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_ignores_carriage_returns_but_not_content() {
        assert_eq!(checksum("a\nb"), checksum("a\r\nb"));
        assert_ne!(checksum("a\nb"), checksum("a\nc"));
    }
}
