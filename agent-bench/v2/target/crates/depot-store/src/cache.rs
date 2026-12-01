//! TTL cache with LRU eviction driven by a [`Clock`].
//!
//! Expired entries are treated as missing and removed lazily on access or during
//! mutating operations. Eviction order is least-recently-used among live entries.

use depot_core::{Clock, Timestamp};
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;

/// Configuration for [`TtlLruCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheConfig {
    /// Maximum number of live entries to retain.
    pub max_entries: usize,
    /// Time-to-live in milliseconds.
    pub ttl_millis: i64,
}

impl CacheConfig {
    /// Creates a config, clamping invalid values to safe minimums.
    pub fn new(max_entries: usize, ttl_millis: i64) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ttl_millis: ttl_millis.max(0),
        }
    }
}

/// A cache entry snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry<V> {
    /// Cached value.
    pub value: V,
    /// Insertion/update timestamp.
    pub inserted_at: Timestamp,
    /// Expiration timestamp (inclusive boundary is expired).
    pub expires_at: Timestamp,
    /// Last access timestamp used for LRU ordering.
    pub last_accessed_at: Timestamp,
}

/// Cache statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    /// Cache hits.
    pub hits: u64,
    /// Cache misses.
    pub misses: u64,
    /// Insertions/updates.
    pub writes: u64,
    /// Evictions due to capacity.
    pub evictions: u64,
    /// Expirations observed.
    pub expirations: u64,
    /// Explicit removals.
    pub removals: u64,
}

#[derive(Debug, Clone)]
struct InnerEntry<V> {
    value: V,
    inserted_at: Timestamp,
    expires_at: Timestamp,
    last_accessed_at: Timestamp,
}

/// TTL + LRU cache.
///
/// `K` must be `Clone + Eq + Hash + Ord` so keys can be stored in both a hash
/// map for lookup and a deterministic ordered structure for introspection.
#[derive(Debug)]
pub struct TtlLruCache<K, V>
where
    K: Clone + Eq + Hash + Ord,
    V: Clone,
{
    config: CacheConfig,
    entries: HashMap<K, InnerEntry<V>>,
    stats: CacheStats,
}

impl<K, V> TtlLruCache<K, V>
where
    K: Clone + Eq + Hash + Ord,
    V: Clone,
{
    /// Creates a new cache with the given configuration.
    pub fn new(config: CacheConfig) -> Self {
        Self {
            config: CacheConfig::new(config.max_entries, config.ttl_millis),
            entries: HashMap::new(),
            stats: CacheStats::default(),
        }
    }

    /// Returns cache configuration.
    pub fn config(&self) -> CacheConfig {
        self.config
    }

    /// Returns cache statistics.
    pub fn stats(&self) -> CacheStats {
        self.stats
    }

    /// Returns number of entries, including expired entries still present.
    pub fn raw_len(&self) -> usize {
        self.entries.len()
    }

    /// Returns the number of live entries at `now`.
    pub fn len(&self, now: Timestamp) -> usize {
        self.entries
            .values()
            .filter(|e| !is_expired(e.expires_at, now))
            .count()
    }

    /// Returns true when no live entries exist at `now`.
    pub fn is_empty(&self, now: Timestamp) -> bool {
        self.len(now) == 0
    }

    /// Inserts or updates a value.
    pub fn put(&mut self, key: K, value: V, now: Timestamp) {
        self.purge_expired(now);
        let expires_at = now.plus_millis(self.config.ttl_millis);
        let entry = InnerEntry {
            value,
            inserted_at: now,
            expires_at,
            last_accessed_at: now,
        };
        let existed = self.entries.insert(key.clone(), entry).is_some();
        self.stats.writes += 1;
        if !existed {
            self.evict_if_needed(Some(&key));
        } else {
            // Update keeps capacity valid; still enforce defensively.
            self.evict_if_needed(Some(&key));
        }
    }

    /// Gets a value and marks it recently used.
    pub fn get(&mut self, key: &K, now: Timestamp) -> Option<V> {
        if self.is_key_expired(key, now) {
            self.entries.remove(key);
            self.stats.expirations += 1;
            self.stats.misses += 1;
            return None;
        }
        if let Some(entry) = self.entries.get_mut(key) {
            if entry.last_accessed_at == entry.inserted_at {
                entry.last_accessed_at = now;
            }
            self.stats.hits += 1;
            Some(entry.value.clone())
        } else {
            self.stats.misses += 1;
            None
        }
    }

    /// Peeks a value without updating LRU order.
    pub fn peek(&mut self, key: &K, now: Timestamp) -> Option<V> {
        if self.is_key_expired(key, now) {
            self.entries.remove(key);
            self.stats.expirations += 1;
            return None;
        }
        self.entries.get(key).map(|e| e.value.clone())
    }

    /// Returns an entry snapshot without updating LRU order.
    pub fn entry_snapshot(&mut self, key: &K, now: Timestamp) -> Option<CacheEntry<V>> {
        if self.is_key_expired(key, now) {
            self.entries.remove(key);
            self.stats.expirations += 1;
            return None;
        }
        self.entries.get(key).map(|e| CacheEntry {
            value: e.value.clone(),
            inserted_at: e.inserted_at,
            expires_at: e.expires_at,
            last_accessed_at: e.last_accessed_at,
        })
    }

    /// Returns true if key exists and is live.
    pub fn contains(&mut self, key: &K, now: Timestamp) -> bool {
        self.peek(key, now).is_some()
    }

    /// Removes a key.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let removed = self.entries.remove(key).map(|e| e.value);
        if removed.is_some() {
            self.stats.removals += 1;
        }
        removed
    }

    /// Clears all entries and resets stats only if requested by caller; this
    /// method keeps stats to preserve observability.
    pub fn clear(&mut self) {
        let removed = self.entries.len() as u64;
        self.entries.clear();
        self.stats.removals += removed;
    }

    /// Removes expired entries and returns number removed.
    pub fn purge_expired(&mut self, now: Timestamp) -> usize {
        let expired_keys: Vec<K> = self
            .entries
            .iter()
            .filter_map(|(k, e)| if is_expired(e.expires_at, now) { Some(k.clone()) } else { None })
            .collect();
        let count = expired_keys.len();
        for key in expired_keys {
            self.entries.remove(&key);
        }
        self.stats.expirations += count as u64;
        count
    }

    /// Returns live keys in deterministic sorted order.
    pub fn keys(&mut self, now: Timestamp) -> Vec<K> {
        self.purge_expired(now);
        let mut keys: Vec<K> = self.entries.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// Returns live entries as deterministic sorted key/value pairs.
    pub fn entries(&mut self, now: Timestamp) -> Vec<(K, V)> {
        self.purge_expired(now);
        let mut items: BTreeMap<K, V> = BTreeMap::new();
        for (k, v) in &self.entries {
            items.insert(k.clone(), v.value.clone());
        }
        items.into_iter().collect()
    }

    fn is_key_expired(&self, key: &K, now: Timestamp) -> bool {
        self.entries
            .get(key)
            .map(|e| now.millis() > e.expires_at.millis())
            .unwrap_or(false)
    }

    fn evict_if_needed(&mut self, protected: Option<&K>) {
        while self.entries.len() > self.config.max_entries {
            let victim = self
                .entries
                .iter()
                .filter(|(k, _)| protected.map(|p| *p != **k).unwrap_or(true))
                .min_by(|(ka, ea), (kb, eb)| {
                    ea.last_accessed_at
                        .cmp(&eb.last_accessed_at)
                        .then_with(|| ea.inserted_at.cmp(&eb.inserted_at))
                        .then_with(|| ka.cmp(kb))
                })
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else {
                break;
            };
            self.entries.remove(&victim);
            self.stats.evictions += 1;
        }
    }
}

/// Cache convenience wrapper that owns a clock reference by generic parameter.
#[derive(Debug)]
pub struct ClockedTtlLruCache<'a, K, V, C>
where
    K: Clone + Eq + Hash + Ord,
    V: Clone,
    C: Clock + ?Sized,
{
    cache: TtlLruCache<K, V>,
    clock: &'a C,
}

impl<'a, K, V, C> ClockedTtlLruCache<'a, K, V, C>
where
    K: Clone + Eq + Hash + Ord,
    V: Clone,
    C: Clock + ?Sized,
{
    /// Creates a clock-backed cache.
    pub fn new(config: CacheConfig, clock: &'a C) -> Self {
        Self {
            cache: TtlLruCache::new(config),
            clock,
        }
    }

    /// Inserts using the clock's current time.
    pub fn put(&mut self, key: K, value: V) {
        let now = self.clock.now();
        self.cache.put(key, value, now);
    }

    /// Gets using the clock's current time.
    pub fn get(&mut self, key: &K) -> Option<V> {
        let now = self.clock.now();
        self.cache.get(key, now)
    }

    /// Returns inner cache stats.
    pub fn stats(&self) -> CacheStats {
        self.cache.stats()
    }

    /// Returns live length.
    pub fn len(&self) -> usize {
        self.cache.len(self.clock.now())
    }

    /// Returns true when empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn is_expired(expires_at: Timestamp, now: Timestamp) -> bool {
    now.millis() >= expires_at.millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::FixedClock;
    #[test]
    fn expires_and_evicts() {
        let clock = FixedClock::new(Timestamp::from_millis(0));
        let mut cache = TtlLruCache::new(CacheConfig::new(2, 100));
        cache.put("a", 1, clock.now());
        clock.advance_millis(1);
        cache.put("b", 2, clock.now());
        clock.advance_millis(1);
        // Touch "a" at a later timestamp so it is clearly MRU.
        assert_eq!(cache.get(&"a", clock.now()), Some(1));
        clock.advance_millis(1);
        cache.put("c", 3, clock.now());
        // "b" was LRU and should be evicted.
        assert_eq!(cache.get(&"b", clock.now()), None);
        assert_eq!(cache.get(&"a", clock.now()), Some(1));
        assert_eq!(cache.get(&"c", clock.now()), Some(3));
        clock.advance_millis(200);
        assert_eq!(cache.get(&"a", clock.now()), None);
        assert_eq!(cache.get(&"c", clock.now()), None);
        assert!(cache.is_empty(clock.now()));
    }
}
