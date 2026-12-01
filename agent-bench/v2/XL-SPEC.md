# agent-bench v2 — "depot" Rust workspace: shared rules for all workers

`target/` is a Cargo workspace for **depot**, a warehouse & fulfillment back-office
service (catalog, inventory, orders, billing, shipping, storage, auth, reporting, scheduler, api). It is the codebase a
token benchmark for coding agents runs against, so it must be big (~25k lines of Rust in
total), realistic, coherent and idiomatic — like a real company's internal service, not
generated filler.

## Layout
- `target/crates/depot-core` — shared primitives (Money, Currency, typed Ids, Timestamp/Clock,
  DomainError, Page/PageRequest, validate). **Read-only for workers.** Read it first.
- one crate per worker under `target/crates/depot-<name>`; each depends ONLY on `depot-core`
  and `std` (no crates.io dependencies, no network).

## Hard rules
1. Write ONLY inside your own crate directory `target/crates/depot-<yours>/` (src/, tests/,
   benches are not needed). Never edit any other file: not the workspace Cargo.toml, not
   depot-core, not other crates, not this file.
2. No new dependencies in Cargo.toml (std + depot-core only). Do not change your Cargo.toml.
3. No git commands that change state (no commit, checkout, reset, stash, branch).
4. Code quality: real, coherent domain logic; `pub` APIs with doc comments; modules split
   into files of roughly 150-600 lines; no `unsafe`; no `todo!()`/`unimplemented!()`; no
   giant generated tables or repetitive copy-paste; no dead modules (everything reachable
   from `lib.rs`). Use `DomainError`/`DomainResult` from depot-core for errors and `Money`
   for all amounts (never f64 for money).
5. Tests: integration tests in `tests/*.rs` of your crate plus unit tests where natural.
   `cargo test -p depot-<yours>` and `cargo build --workspace` must be green, with zero
   compiler warnings in your crate (`cargo build -p depot-<yours> 2>&1 | grep warning`
   must be empty). Use `cargo clippy` only if available; not required.
6. Size: your crate should end at ~2,400-3,000 lines of Rust (src + tests), of which at
   least ~1,800 in src. Keep going until you reach that.
7. Determinism: no randomness, no real time in logic (take a `&dyn Clock` or a `Timestamp`
   argument), no threads unless your assignment asks for it, no file system access outside
   what your assignment asks for (and then only under a path passed in by the caller / a temp
   dir in tests).
8. Write files in large chunks to keep the number of turns low. Use `CARGO_BUILD_JOBS=2`.
