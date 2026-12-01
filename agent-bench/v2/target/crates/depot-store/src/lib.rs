//! # depot-store
//!
//! Storage and infrastructure primitives for the depot workspace.
//!
//! This crate provides deterministic, in-process storage building blocks used by
//! higher-level depot services. All domain errors flow through
//! [`depot_core::DomainError`] / [`depot_core::DomainResult`], and time-dependent
//! behavior is driven by [`depot_core::Clock`] or explicit [`depot_core::Timestamp`]
//! values.
//!
//! ## Module structure
//!
//! - [`json`] — A small JSON value model with a hand-written parser, compact
//!   serializer, and pretty printer. Supports strings with escapes including
//!   `\uXXXX`, numbers, booleans, null, arrays, and nested objects.
//! - [`csv`] — RFC 4180 CSV reader and writer. Handles quoted fields, escaped
//!   quotes, embedded newlines/commas, and header-mapped record access.
//! - [`repository`] — A generic key-value [`repository::Repository`] trait with an
//!   in-memory implementation and a file-backed implementation using a write-ahead
//!   append log, snapshots, compaction, and recovery on open.
//! - [`cache`] — A TTL cache with LRU eviction driven by a [`depot_core::Clock`].
//! - [`idempotency`] — An idempotency-key store that remembers responses for a TTL
//!   and rejects reuse of the same key with a different payload hash.
//! - [`outbox`] — An append-only outbox/event log with monotonic offsets and named
//!   consumer cursors.
//! - [`query`] — A small filter expression parser and evaluator for JSON values,
//!   supporting comparisons, `AND`/`OR`/`NOT`, precedence, and parentheses.
//! - [`migration`] — Versioned record migration helpers for evolving stored JSON
//!   payloads across schema versions.
//! - [`store`] — A [`store::Store`] facade that composes repository, cache,
//!   idempotency, and outbox concerns behind a single ergonomic API.
//!
//! ## Design notes
//!
//! - No randomness, no real wall-clock reads in logic, no threads.
//! - Filesystem access is confined to [`repository`] file-backed storage and only
//!   under caller-provided paths.
//! - The crate has no dependencies beyond `std` and `depot-core`.

pub mod cache;
pub mod csv;
pub mod idempotency;
pub mod json;
pub mod migration;
pub mod outbox;
pub mod query;
pub mod repository;
pub mod store;

pub use cache::{CacheConfig, CacheEntry, CacheStats, ClockedTtlLruCache, TtlLruCache};
pub use csv::{CsvReader, CsvRecord, CsvWriter};
pub use idempotency::{ClockedIdempotencyStore, IdempotencyOutcome, IdempotencyRecord, IdempotencyStore, PayloadHash};
pub use json::{JsonNumber, JsonValue};
pub use migration::{Migration, MigrationRegistry, VersionedRecord};
pub use outbox::{ConsumerCursor, OutboxEvent, OutboxLog};
pub use query::{CompareOp, FilterExpr, FilterValue};
pub use repository::{DisplayFromStrKeyCodec, FileBackedRepository, I64Codec, InMemoryRepository, JsonValueCodec, KeyCodec, Repository, StoreCodec, StringCodec};
pub use store::{ClockedStore, IdempotentResponse, Store, StoreConfig};
