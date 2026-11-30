# Worker w6 — crate `depot-store`

Your crate: `target/crates/depot-store/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Storage & infrastructure. Modules: a tiny JSON value type with a hand-written parser and serializer (strings with escapes incl. \uXXXX, numbers, nested arrays/objects, pretty printer), a CSV reader/writer (RFC 4180: quoted fields, escaped quotes, embedded newlines and commas, header mapping), a generic in-memory key-value Repository<K,V> trait with an in-memory impl and a file-backed impl (write-ahead append log + snapshot + compaction, recovery on open, under a dir path passed by the caller; use std::fs only in that module; tests use std::env::temp_dir with unique subdirs), a TTL cache with LRU eviction driven by a Clock, an idempotency-key store (remember response for a key for a TTL, reject same key with different payload hash), an outbox/event log with offsets and consumer cursors, a simple query/filter expression parser (e.g. 'status = paid AND total >= 1000' with precedence and parentheses) evaluated against JSON values, migration/versioning of stored records, and a Store facade.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
