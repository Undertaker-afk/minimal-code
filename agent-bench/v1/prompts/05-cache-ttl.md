---
id: "05"
title: Add expiry (TTL) to the LRU cache
difficulty: 5
category: feature
checks: checks/05
---
Extend `LruCache` in `src/cache.ts` with time-based expiry, without breaking
the current API:

- New optional constructor argument:
  `new LruCache<K, V>(capacity, { ttlMs?: number, now?: () => number })`.
  `ttlMs` is the default time-to-live for entries; without it, entries never
  expire. `now` returns the current time in milliseconds (default
  `Date.now`) so tests can use a fake clock.
- `set(key, value, ttlMs?)`: an optional per-entry TTL overrides the
  default. Setting an existing key refreshes its value and its expiry.
- An entry stored at time `t` with TTL `x` is expired when `now() >= t + x`.
  Expired entries behave as if they were not there: `get` returns `undefined`,
  `has` returns `false`, `size` does not count them, and they do not take up
  capacity (adding a new entry must not evict a live entry while an expired
  one exists).
- New method `prune(): number` removes all expired entries and returns how
  many it removed.
- LRU eviction keeps working as before.

Add tests with a fake clock. `bun test` must pass.
