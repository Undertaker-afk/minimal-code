//! Idempotency-key store.
//!
//! The store remembers a response payload for a key until TTL expiry. Reusing the
//! same key with the same payload hash returns the stored response. Reusing the
//! same key with a different payload hash is rejected as a conflict.

use depot_core::{Clock, DomainError, DomainResult, Timestamp};
use std::collections::BTreeMap;

/// A simple deterministic payload hash.
///
/// The hash is not cryptographic; it is intended for detecting accidental or
/// conflicting reuse of an idempotency key within this in-process store.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PayloadHash(pub String);

impl PayloadHash {
    /// Computes a deterministic FNV-1a 64-bit hash of payload bytes and returns
    /// it as a hex string.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        const OFFSET: u64 = 0xcbf29ce484222325;
        const PRIME: u64 = 0x100000001b3;
        let mut hash = OFFSET;
        for b in bytes {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(PRIME);
        }
        Self(format!("{hash:016x}"))
    }

    /// Hashes a string payload.
    pub fn from_str(payload: &str) -> Self {
        Self::from_bytes(payload.as_bytes())
    }

    /// Returns the hash string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for PayloadHash {
    fn from(value: &str) -> Self {
        PayloadHash::from_str(value)
    }
}

/// Stored idempotency record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyRecord {
    /// The idempotency key.
    pub key: String,
    /// Payload hash bound to the key.
    pub payload_hash: PayloadHash,
    /// Stored response payload.
    pub response: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Expiration timestamp.
    pub expires_at: Timestamp,
}

impl IdempotencyRecord {
    /// Returns true if the record is expired at `now`.
    pub fn is_expired(&self, now: Timestamp) -> bool {
        now.millis() >= self.expires_at.millis()
    }
}

/// Result of attempting to store or replay an idempotency key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdempotencyOutcome {
    /// A new record was stored.
    Stored(IdempotencyRecord),
    /// An existing matching record was replayed.
    Replayed(IdempotencyRecord),
}

/// In-memory idempotency store with TTL expiration.
#[derive(Debug, Clone, Default)]
pub struct IdempotencyStore {
    records: BTreeMap<String, IdempotencyRecord>,
}

impl IdempotencyStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self {
            records: BTreeMap::new(),
        }
    }

    /// Returns number of records including expired ones.
    pub fn raw_len(&self) -> usize {
        self.records.len()
    }

    /// Returns number of live records at `now`.
    pub fn len(&self, now: Timestamp) -> usize {
        self.records.values().filter(|r| !r.is_expired(now)).count()
    }

    /// Returns true when there are no live records.
    pub fn is_empty(&self, now: Timestamp) -> bool {
        self.len(now) == 0
    }

    /// Removes expired records and returns the number removed.
    pub fn purge_expired(&mut self, now: Timestamp) -> usize {
        let keys: Vec<String> = self
            .records
            .iter()
            .filter_map(|(k, r)| if r.is_expired(now) { Some(k.clone()) } else { None })
            .collect();
        let count = keys.len();
        for key in keys {
            self.records.remove(&key);
        }
        count
    }

    /// Gets a live record by key.
    pub fn get(&mut self, key: &str, now: Timestamp) -> Option<IdempotencyRecord> {
        let expired = self.records.get(key).map(|r| r.is_expired(now)).unwrap_or(false);
        if expired {
            self.records.remove(key);
            return None;
        }
        self.records.get(key).cloned()
    }

    /// Stores or replays an idempotency record.
    ///
    /// - If the key is unknown or expired, stores the response and returns
    ///   [`IdempotencyOutcome::Stored`].
    /// - If the key exists with the same payload hash, returns
    ///   [`IdempotencyOutcome::Replayed`].
    /// - If the key exists with a different payload hash, returns
    ///   [`DomainError::Conflict`].
    pub fn remember(
        &mut self,
        key: impl Into<String>,
        payload_hash: PayloadHash,
        response: impl Into<String>,
        ttl_millis: i64,
        now: Timestamp,
    ) -> DomainResult<IdempotencyOutcome> {
        let key = key.into();
        if key.trim().is_empty() {
            return Err(DomainError::invalid("idempotency.key", "must not be empty"));
        }
        if ttl_millis < 0 {
            return Err(DomainError::invalid(
                "idempotency.ttl_millis",
                "must be >= 0",
            ));
        }
        self.purge_expired(now);

        if let Some(existing) = self.records.get(&key).cloned() {
            if existing.payload_hash == payload_hash {
                return Ok(IdempotencyOutcome::Replayed(existing));
            }
            return Err(DomainError::Conflict(format!(
                "idempotency key '{key}' reused with different payload hash"
            )));
        }

        let record = IdempotencyRecord {
            key: key.clone(),
            payload_hash,
            response: response.into(),
            created_at: now,
            expires_at: now.plus_millis(ttl_millis),
        };
        self.records.insert(key, record.clone());
        Ok(IdempotencyOutcome::Stored(record))
    }

    /// Convenience wrapper for hashing raw payload bytes.
    pub fn remember_bytes(
        &mut self,
        key: impl Into<String>,
        payload: &[u8],
        response: impl Into<String>,
        ttl_millis: i64,
        now: Timestamp,
    ) -> DomainResult<IdempotencyOutcome> {
        self.remember(
            key,
            PayloadHash::from_bytes(payload),
            response,
            ttl_millis,
            now,
        )
    }

    /// Erases a key regardless of expiry.
    pub fn remove(&mut self, key: &str) -> bool {
        self.records.remove(key).is_some()
    }

    /// Clears all records.
    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// Returns live keys in deterministic order.
    pub fn keys(&mut self, now: Timestamp) -> Vec<String> {
        self.purge_expired(now);
        self.records.keys().cloned().collect()
    }
}

/// Clock-driven idempotency helper.
#[derive(Debug)]
pub struct ClockedIdempotencyStore<'a, C: Clock + ?Sized> {
    store: IdempotencyStore,
    clock: &'a C,
    ttl_millis: i64,
}

impl<'a, C: Clock + ?Sized> ClockedIdempotencyStore<'a, C> {
    /// Creates a clock-backed store with a fixed TTL.
    pub fn new(clock: &'a C, ttl_millis: i64) -> Self {
        Self {
            store: IdempotencyStore::new(),
            clock,
            ttl_millis: ttl_millis.max(0),
        }
    }

    /// Stores or replays using the configured clock/TTL.
    pub fn remember(
        &mut self,
        key: impl Into<String>,
        payload_hash: PayloadHash,
        response: impl Into<String>,
    ) -> DomainResult<IdempotencyOutcome> {
        let now = self.clock.now();
        self.store
            .remember(key, payload_hash, response, self.ttl_millis, now)
    }

    /// Returns a live record.
    pub fn get(&mut self, key: &str) -> Option<IdempotencyRecord> {
        self.store.get(key, self.clock.now())
    }

    /// Returns inner stats-like length.
    pub fn len(&self) -> usize {
        self.store.len(self.clock.now())
    }

    /// Returns true when empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_key_different_payload_conflicts() {
        let mut store = IdempotencyStore::new();
        let now = Timestamp::from_millis(0);
        store
            .remember("k", PayloadHash::from_str("a"), "r1", 1000, now)
            .expect("store");
        let err = store
            .remember("k", PayloadHash::from_str("b"), "r2", 1000, now)
            .expect_err("conflict");
        assert_eq!(err.code(), "conflict");
    }
}
