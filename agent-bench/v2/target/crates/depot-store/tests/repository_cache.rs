use depot_store::{Repository, FileBackedRepository, InMemoryRepository, StringCodec, I64Codec};
use depot_store::{TtlLruCache, CacheConfig};
use depot_core::{Clock, DomainError, DomainResult, FixedClock, Timestamp};

use std::sync::Arc;

fn temp_dir(name: &str) -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    p.push(format!("depot-store-test-{name}-{nanos}"));
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn inmemory_repository_crud() {
    let mut repo = InMemoryRepository::<String, String>::new();
    repo.put("k1".to_string(), "v1".to_string()).unwrap();
    assert_eq!(repo.get(&"k1".to_string()).unwrap(), Some("v1".to_string()));
    assert_eq!(repo.contains(&"k1".to_string()).unwrap(), true);
    assert_eq!(repo.len().unwrap(), 1);
    assert_eq!(repo.delete(&"k1".to_string()).unwrap(), true);
    assert_eq!(repo.is_empty().unwrap(), true);
    assert_eq!(repo.delete(&"k1".to_string()).unwrap(), false);
}

#[test]
fn inmemory_repository_keys_and_values() {
    let mut repo = InMemoryRepository::<i32, String>::new();
    repo.put(1, "one".into()).unwrap();
    repo.put(3, "three".into()).unwrap();
    repo.put(2, "two".into()).unwrap();
    let keys = repo.keys().unwrap();
    assert_eq!(keys, vec![1, 2, 3]);
    let vals = repo.values();
    assert_eq!(vals, vec!["one", "two", "three"]);
}

#[test]
fn inmemory_repository_clear() {
    let mut repo = InMemoryRepository::<String, String>::new();
    repo.put("a".to_string(), "1".to_string()).unwrap();
    repo.put("b".to_string(), "2".to_string()).unwrap();
    repo.put("c".to_string(), "3".to_string()).unwrap();
    repo.clear().unwrap();
    assert_eq!(repo.is_empty().unwrap(), true);
    assert_eq!(repo.len().unwrap(), 0);
}

#[test]
fn inmemory_repository_delete_nonexistent() {
    let mut repo = InMemoryRepository::<String, String>::new();
    assert_eq!(repo.delete(&"missing".to_string()).unwrap(), false);
}

#[test]
fn inmemory_duplicate_put() {
    let mut repo = InMemoryRepository::<String, String>::new();
    repo.put("k".to_string(), "v1".to_string()).unwrap();
    repo.put("k".to_string(), "v2".to_string()).unwrap();
    assert_eq!(repo.get(&"k".to_string()).unwrap(), Some("v2".to_string()));
    let vals = repo.values();
    assert_eq!(vals.len(), 1);
}

#[test]
fn filebacked_repository_open_close() {
    let dir = temp_dir("t");
    let mut repo = FileBackedRepository::<String, String, StringCodec, StringCodec>::open(&dir, StringCodec, StringCodec).unwrap();
    repo.put("k1".to_string(), "v1".to_string()).unwrap();
    repo.put("k2".to_string(), "v2".to_string()).unwrap();
    let got = repo.get(&"k1".to_string()).unwrap();
    assert_eq!(got, Some("v1".to_string()));
    let got2 = repo.get(&"k3".to_string()).unwrap();
    assert_eq!(got2, None);
    let keys = repo.keys().unwrap();
    assert_eq!(keys, vec!["k1", "k2"]);
    let len = repo.len().unwrap();
    assert_eq!(len, 2);
    repo.clear().unwrap();
    assert_eq!(repo.is_empty().unwrap(), true);
}

#[test]
fn filebacked_repository_compaction() {
    let dir = temp_dir("t");
    let mut repo = FileBackedRepository::<String, String, StringCodec, StringCodec>::open(&dir, StringCodec, StringCodec).unwrap();
    repo.set_compaction_threshold(1000);
    for i in 0..300 {
        repo.put(format!("k{i}"), format!("v{i}")).unwrap();
    }
    assert_eq!(repo.len().unwrap(), 300);
    assert!(repo.log_len() >= 300);
    repo.compact().unwrap();
    assert_eq!(repo.len().unwrap(), 300);
    assert_eq!(repo.log_len(), 0);
}

#[test]
fn filebacked_repository_delete_and_recovery() {
    let dir = temp_dir("t");
    {
        let mut repo = FileBackedRepository::<String, String, StringCodec, StringCodec>::open(&dir, StringCodec, StringCodec).unwrap();
        repo.put("k1".to_string(), "v1".to_string()).unwrap();
        repo.delete(&"k1".to_string()).unwrap();
    }
    // Open again: deleted entries should be gone.
    let mut repo = FileBackedRepository::<String, String, StringCodec, StringCodec>::open(&dir, StringCodec, StringCodec).unwrap();
    assert_eq!(repo.get(&"k1".to_string()).unwrap(), None);
    repo.put("k1".to_string(), "v1_new".to_string()).unwrap();
    assert_eq!(repo.get(&"k1".to_string()).unwrap(), Some("v1_new".to_string()));
}

#[test]
fn filebacked_repository_entries_values() {
    let dir = temp_dir("t");
    let mut repo = FileBackedRepository::<String, String, StringCodec, StringCodec>::open(&dir, StringCodec, StringCodec).unwrap();
    repo.put("1".to_string(), "10".to_string()).unwrap();
    repo.put("2".to_string(), "20".to_string()).unwrap();
    repo.put("3".to_string(), "30".to_string()).unwrap();
    let entries = repo.entries().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].0, "1");
    let values = repo.values().unwrap();
    assert_eq!(values, vec!["10".to_string(), "20".to_string(), "30".to_string()]);
}

#[test]
fn cache_basic_put_and_get() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(3, 1000));
    cache.put("a", 1, clock.now());
    cache.put("b", 2, clock.now());
    cache.put("c", 3, clock.now());
    assert_eq!(cache.get(&"a", clock.now()), Some(1));
    assert_eq!(cache.len(clock.now()), 3);
    assert_eq!(cache.is_empty(clock.now()), false);
    cache.purge_expired(clock.now());
}

#[test]
fn cache_expiry() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(2, 100));
    cache.put("a", 1, clock.now());
    assert_eq!(cache.get(&"a", clock.now()), Some(1));
    clock.advance_millis(100);
    // expire but still in raw_len until purge_expired
    assert_eq!(cache.raw_len(), 1);
    cache.purge_expired(clock.now());
    assert_eq!(cache.raw_len(), 0);
    assert_eq!(cache.is_empty(clock.now()), true);
}

#[test]
fn cache_eviction() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(2, 1000));
    cache.put("a", 1, clock.now());
    clock.advance_millis(1);
    cache.put("b", 2, clock.now());
    clock.advance_millis(1);
    // Touch "a" so it becomes MRU (last_accessed_at=2) while b stays at 1.
    assert_eq!(cache.get(&"a", clock.now()), Some(1));
    clock.advance_millis(1);
    cache.put("c", 3, clock.now()); // evicts b (LRU)
    assert_eq!(cache.len(clock.now()), 2);
    assert_eq!(cache.get(&"b", clock.now()), None);
    assert_eq!(cache.get(&"a", clock.now()), Some(1));
    assert_eq!(cache.get(&"c", clock.now()), Some(3));
}

#[test]
fn cache_contains_get_peek() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(5, 1000));
    cache.put("a", 42, clock.now());
    cache.put("b", 99, clock.now());
    assert_eq!(cache.contains(&"a", clock.now()), true);
    assert_eq!(cache.contains(&"missing", clock.now()), false);
    assert_eq!(cache.peek(&"a", clock.now()), Some(42));
    assert_eq!(cache.peek(&"missing", clock.now()), None);
    assert_eq!(cache.get(&"a", clock.now()), Some(42));
    // get updated last_accessed_at
    cache.contains(&"a", clock.now());
}

#[test]
fn cache_clear_and_stats() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(3, 1000));
    cache.put("a", 1, clock.now());
    cache.put("b", 2, clock.now());
    cache.put("c", 3, clock.now());
    cache.clear();
    assert_eq!(cache.raw_len(), 0);
    assert_eq!(cache.stats().hits, 0);
    assert_eq!(cache.stats().writes, 3);
    assert_eq!(cache.stats().evictions, 0);
}

#[test]
fn cache_purge_expired_stats() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(3, 50));
    cache.put("a", 1, clock.now());
    cache.put("b", 2, clock.now());
    clock.advance_millis(100);
    cache.purge_expired(clock.now());
    assert_eq!(cache.stats().expirations, 2);
    assert_eq!(cache.raw_len(), 0);
}

#[test]
fn clocked_ttl_lru_cache_owned_clock() {
    use depot_core::FixedClock;
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = depot_store::ClockedTtlLruCache::new(
        depot_store::CacheConfig::new(2, 100),
        &clock,
    );
    cache.put("a", 1);
    clock.advance_millis(1);
    cache.put("b", 2);
    clock.advance_millis(50);
    // "a" expires at 100, "b" at 101, now=51 so both alive
    assert_eq!(cache.get(&"a"), Some(1));
    assert_eq!(cache.get(&"b"), Some(2));
    clock.advance_millis(60);
    assert_eq!(cache.len(), 0);
}
