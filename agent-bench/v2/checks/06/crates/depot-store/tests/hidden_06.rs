use depot_core::{Clock, FixedClock, Timestamp};
use depot_store::{CacheConfig, TtlLruCache};

#[test]
fn expiry_boundary_is_inclusive() {
    // TTL 100ms: inserted at t=1000, expires_at = 1100.
    // At exactly t=1100 the entry must be treated as expired.
    let clock = FixedClock::new(Timestamp::from_millis(1000));
    let mut cache = TtlLruCache::new(CacheConfig::new(10, 100));
    cache.put("k", "v", clock.now());

    clock.advance_millis(99);
    assert_eq!(cache.get(&"k", clock.now()), Some("v"));

    clock.advance_millis(1); // now == expires_at == 1100
    assert_eq!(cache.peek(&"k", clock.now()), None, "peek at expiry instant should miss");
    assert_eq!(cache.contains(&"k", clock.now()), false, "contains at expiry instant should be false");

    let clock2 = FixedClock::new(Timestamp::from_millis(2000));
    let mut cache2 = TtlLruCache::new(CacheConfig::new(10, 100));
    cache2.put("k", "v", clock2.now());
    clock2.advance_millis(100);
    assert_eq!(cache2.get(&"k", clock2.now()), None, "get at expiry instant should miss");
    assert_eq!(cache2.len(clock2.now()), 0);
}

#[test]
fn get_refreshes_lru_recency() {
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut cache = TtlLruCache::new(CacheConfig::new(2, 10_000));

    cache.put("a", 1, clock.now());
    clock.advance_millis(1);
    cache.put("b", 2, clock.now());
    // First access refreshes "a".
    assert_eq!(cache.get(&"a", clock.now()), Some(1));
    clock.advance_millis(1);
    // Second access should also refresh "a", keeping it newer than "b".
    assert_eq!(cache.get(&"a", clock.now()), Some(1));
    clock.advance_millis(1);

    // Inserting "c" should evict the least-recently-used live entry: "b".
    cache.put("c", 3, clock.now());

    assert_eq!(cache.get(&"b", clock.now()), None, "b should have been evicted as LRU");
    assert_eq!(cache.get(&"a", clock.now()), Some(1), "a should remain after being touched by get");
    assert_eq!(cache.get(&"c", clock.now()), Some(3), "c should be present");
}
