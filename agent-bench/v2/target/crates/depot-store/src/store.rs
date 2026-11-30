//! Store facade composing repository, cache, idempotency, and outbox.
//!
//! [`Store`] provides an ergonomic API for common storage workflows:
//! - cached reads/writes through a repository,
//! - idempotent command execution with remembered responses,
//! - event emission to an outbox.

use crate::cache::{CacheConfig, CacheStats, TtlLruCache};
use crate::idempotency::{IdempotencyOutcome, IdempotencyStore, PayloadHash};
use crate::outbox::OutboxLog;
use crate::repository::Repository;
use depot_core::{Clock, DomainError, DomainResult, Timestamp};
use std::fmt;
use std::hash::Hash;

/// Store configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreConfig {
    /// Cache capacity.
    pub cache_max_entries: usize,
    /// Cache TTL in milliseconds.
    pub cache_ttl_millis: i64,
    /// Idempotency TTL in milliseconds.
    pub idempotency_ttl_millis: i64,
}

impl StoreConfig {
    /// Creates a config with clamped minimums.
    pub fn new(cache_max_entries: usize, cache_ttl_millis: i64, idempotency_ttl_millis: i64) -> Self {
        Self {
            cache_max_entries: cache_max_entries.max(1),
            cache_ttl_millis: cache_ttl_millis.max(0),
            idempotency_ttl_millis: idempotency_ttl_millis.max(0),
        }
    }
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            cache_max_entries: 1024,
            cache_ttl_millis: 60_000,
            idempotency_ttl_millis: 300_000,
        }
    }
}

/// Result of an idempotent command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotentResponse {
    /// Whether the response was replayed.
    pub replayed: bool,
    /// Response payload.
    pub response: String,
}

/// Composed storage facade.
///
/// The facade is generic over the repository implementation, allowing tests and
/// callers to use in-memory or file-backed repositories.
pub struct Store<K, V, R>
where
    K: Clone + Eq + Hash + Ord + fmt::Debug,
    V: Clone + fmt::Debug,
    R: Repository<K, V>,
{
    repo: R,
    cache: TtlLruCache<K, V>,
    idempotency: IdempotencyStore,
    outbox: OutboxLog,
    config: StoreConfig,
}

impl<K, V, R> fmt::Debug for Store<K, V, R>
where
    K: Clone + Eq + Hash + Ord + fmt::Debug,
    V: Clone + fmt::Debug,
    R: Repository<K, V> + fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("repo", &self.repo)
            .field("cache", &self.cache)
            .field("idempotency", &self.idempotency)
            .field("outbox", &self.outbox)
            .field("config", &self.config)
            .finish()
    }
}

impl<K, V, R> Store<K, V, R>
where
    K: Clone + Eq + Hash + Ord + fmt::Debug,
    V: Clone + fmt::Debug,
    R: Repository<K, V>,
{
    /// Creates a new store facade.
    pub fn new(repo: R, config: StoreConfig) -> Self {
        let cache = TtlLruCache::new(CacheConfig::new(
            config.cache_max_entries,
            config.cache_ttl_millis,
        ));
        Self {
            repo,
            cache,
            idempotency: IdempotencyStore::new(),
            outbox: OutboxLog::new(),
            config,
        }
    }

    /// Returns the store configuration.
    pub fn config(&self) -> StoreConfig {
        self.config
    }

    /// Returns a reference to the repository.
    pub fn repository(&self) -> &R {
        &self.repo
    }

    /// Returns a mutable reference to the repository.
    pub fn repository_mut(&mut self) -> &mut R {
        &mut self.repo
    }

    /// Returns cache statistics.
    pub fn cache_stats(&self) -> CacheStats {
        self.cache.stats()
    }

    /// Returns a reference to the outbox.
    pub fn outbox(&self) -> &OutboxLog {
        &self.outbox
    }

    /// Returns a mutable reference to the outbox.
    pub fn outbox_mut(&mut self) -> &mut OutboxLog {
        &mut self.outbox
    }

    /// Returns a mutable reference to the idempotency store.
    pub fn idempotency_mut(&mut self) -> &mut IdempotencyStore {
        &mut self.idempotency
    }

    /// Gets a value, checking cache before repository.
    pub fn get(&mut self, key: &K, now: Timestamp) -> DomainResult<Option<V>> {
        if let Some(value) = self.cache.get(key, now) {
            return Ok(Some(value));
        }
        let value = self.repo.get(key)?;
        if let Some(v) = &value {
            self.cache.put(key.clone(), v.clone(), now);
        }
        Ok(value)
    }

    /// Gets a value bypassing cache.
    pub fn get_uncached(&self, key: &K) -> DomainResult<Option<V>> {
        self.repo.get(key)
    }

    /// Puts a value into repository and cache.
    pub fn put(&mut self, key: K, value: V, now: Timestamp) -> DomainResult<()> {
        self.repo.put(key.clone(), value.clone())?;
        self.cache.put(key, value, now);
        Ok(())
    }

    /// Puts a value and appends an outbox event in the same logical operation.
    ///
    /// The operation is not transactional across process crashes; callers needing
    /// stronger guarantees should use the file-backed repository/outbox patterns
    /// directly with application-specific recovery.
    pub fn put_and_emit(
        &mut self,
        key: K,
        value: V,
        event_kind: impl Into<String>,
        event_payload: impl Into<String>,
        now: Timestamp,
    ) -> DomainResult<u64> {
        self.put(key, value, now)?;
        self.outbox.append(event_kind, event_payload, now)
    }

    /// Deletes a value from repository and cache.
    pub fn delete(&mut self, key: &K) -> DomainResult<bool> {
        let removed = self.repo.delete(key)?;
        if removed {
            self.cache.remove(key);
        }
        Ok(removed)
    }

    /// Deletes a value and emits an outbox event when deletion occurs.
    pub fn delete_and_emit(
        &mut self,
        key: &K,
        event_kind: impl Into<String>,
        event_payload: impl Into<String>,
        now: Timestamp,
    ) -> DomainResult<Option<u64>> {
        let removed = self.delete(key)?;
        if removed {
            let offset = self.outbox.append(event_kind, event_payload, now)?;
            Ok(Some(offset))
        } else {
            Ok(None)
        }
    }

    /// Executes an idempotent command.
    ///
    /// If the idempotency key has been seen with the same payload hash, the
    /// stored response is returned. If it has been seen with a different hash,
    /// a conflict error is returned. Otherwise, `execute` is invoked and its
    /// response is remembered.
    pub fn execute_idempotent<F>(
        &mut self,
        key: impl Into<String>,
        payload_hash: PayloadHash,
        now: Timestamp,
        execute: F,
    ) -> DomainResult<IdempotentResponse>
    where
        F: FnOnce(&mut Self) -> DomainResult<String>,
    {
        let key = key.into();
        if let Some(existing) = self.idempotency.get(&key, now) {
            if existing.payload_hash == payload_hash {
                return Ok(IdempotentResponse {
                    replayed: true,
                    response: existing.response,
                });
            }
            return Err(DomainError::Conflict(format!(
                "idempotency key '{key}' reused with different payload hash"
            )));
        }

        let response = execute(self)?;
        let outcome = self.idempotency.remember(
            key,
            payload_hash,
            response.clone(),
            self.config.idempotency_ttl_millis,
            now,
        )?;
        match outcome {
            IdempotencyOutcome::Stored(_) => Ok(IdempotentResponse {
                replayed: false,
                response,
            }),
            IdempotencyOutcome::Replayed(record) => Ok(IdempotentResponse {
                replayed: true,
                response: record.response,
            }),
        }
    }

    /// Purges expired cache and idempotency entries.
    pub fn purge_expired(&mut self, now: Timestamp) -> (usize, usize) {
        let cache = self.cache.purge_expired(now);
        let idem = self.idempotency.purge_expired(now);
        (cache, idem)
    }

    /// Returns repository keys.
    pub fn keys(&self) -> DomainResult<Vec<K>> {
        self.repo.keys()
    }

    /// Returns repository length.
    pub fn len(&self) -> DomainResult<usize> {
        self.repo.len()
    }

    /// Returns true when repository is empty.
    pub fn is_empty(&self) -> DomainResult<bool> {
        self.repo.is_empty()
    }
}

/// Clock-bound store helper.
pub struct ClockedStore<'a, K, V, R, C>
where
    K: Clone + Eq + Hash + Ord + fmt::Debug,
    V: Clone + fmt::Debug,
    R: Repository<K, V>,
    C: Clock + ?Sized,
{
    inner: Store<K, V, R>,
    clock: &'a C,
}

impl<'a, K, V, R, C> fmt::Debug for ClockedStore<'a, K, V, R, C>
where
    K: Clone + Eq + Hash + Ord + fmt::Debug,
    V: Clone + fmt::Debug,
    R: Repository<K, V> + fmt::Debug,
    C: Clock + ?Sized,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClockedStore")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl<'a, K, V, R, C> ClockedStore<'a, K, V, R, C>
where
    K: Clone + Eq + Hash + Ord + fmt::Debug,
    V: Clone + fmt::Debug,
    R: Repository<K, V>,
    C: Clock + ?Sized,
{
    /// Creates a clock-backed store facade.
    pub fn new(repo: R, config: StoreConfig, clock: &'a C) -> Self {
        Self {
            inner: Store::new(repo, config),
            clock,
        }
    }

    /// Returns the current timestamp.
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// Gets a value using the clock.
    pub fn get(&mut self, key: &K) -> DomainResult<Option<V>> {
        let now = self.now();
        self.inner.get(key, now)
    }

    /// Puts a value using the clock.
    pub fn put(&mut self, key: K, value: V) -> DomainResult<()> {
        let now = self.now();
        self.inner.put(key, value, now)
    }

    /// Deletes a value.
    pub fn delete(&mut self, key: &K) -> DomainResult<bool> {
        self.inner.delete(key)
    }

    /// Executes an idempotent command using the clock.
    pub fn execute_idempotent<F>(
        &mut self,
        key: impl Into<String>,
        payload_hash: PayloadHash,
        execute: F,
    ) -> DomainResult<IdempotentResponse>
    where
        F: FnOnce(&mut Store<K, V, R>) -> DomainResult<String>,
    {
        let now = self.now();
        self.inner.execute_idempotent(key, payload_hash, now, execute)
    }

    /// Returns inner store.
    pub fn inner(&self) -> &Store<K, V, R> {
        &self.inner
    }

    /// Returns mutable inner store.
    pub fn inner_mut(&mut self) -> &mut Store<K, V, R> {
        &mut self.inner
    }
}
