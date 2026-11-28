//! Snapshot store: content tags, per-path version chains, seen lines, and line maps.
//!
//! Tags are the low 16 bits of an xxh3-64 over text whose trailing spaces, tabs, and CRs
//! were stripped per line (PLAN.md §8.3). A path keeps at most four versions; the store
//! keeps at most 256 paths and 64 MiB of retained text.

mod linemap;
mod seen;
mod store;
mod tag;

pub use linemap::{AnchorLoc, LineMap, MappedKind, MappedLoc, RemapFail};
pub use mc_text::{DecodeError, Eol, Normalized};
pub use seen::SeenSet;
pub use store::{
    Budget, CallId, DEFAULT_BUDGET_BYTES, DEFAULT_MAX_PATHS, DEFAULT_MAX_VERSIONS, DEFAULT_RETAIN_TEXT_MAX,
    DEFAULT_TAG_MAX, NOOP_HARD_LIMIT, NoopVerdict, Origin, Provenance, RecordOutcome, ResolveError, Snapshot, Store,
    StoreError, Version,
};
pub use tag::{Minted, canonical_bytes, content_hash, is_register_name, mint_tag, payload_hash};
