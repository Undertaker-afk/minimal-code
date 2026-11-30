# Maintainer notes (spoilers: where each planted bug is)

## Task 01 maintainer notes

## Bugs (both in `target/crates/depot-catalog/src/promotion.rs`)

### 1) Min-subtotal threshold is exclusive instead of inclusive
- **Location:** `PromotionEngine::evaluate`, min-subtotal guard.
- **Bug:** `if cart_subtotal.minor <= min.minor { continue; }` rejects carts whose subtotal is exactly the configured minimum.
- **Fix:** change to `if cart_subtotal.minor < min.minor { continue; }`.

### 2) Stacked discounts depend on evaluation order / cap applied incorrectly
- **Location:** `PromotionEngine::evaluate`, stackable-promotion accumulation and post-cap.
- **Bug:** stackable promotions are skipped when adding them would exceed subtotal (`next_total.minor > cart_subtotal.minor { continue; }`), and capping is done by trimming from the end in reverse iteration. This makes the final applied discount depend on promotion order and can allocate cap inconsistently.
- **Fix:** accumulate eligible stackable discounts, then cap total discount to cart subtotal in a deterministic way that does not depend on input order for the effective total. The reference implementation computes total discount and proportionally/linearly caps applications from the front so remaining budget is consumed in evaluation order but total never exceeds subtotal; alternatively ensure total is capped to subtotal and order-independent for total. Concretely, restore the original logic:
  - for stackable promotions when no exclusive is active: push application (do not skip based on running total).
  - after collecting applications: compute `total_discount`; if it exceeds `cart_subtotal`, cap by walking applications in forward order, taking `min(app.discount.minor, remaining)`, decrementing remaining, and retaining non-zero discounts.

Reference correct evaluate tail:

```rust
let total_discount = applications
    .iter()
    .try_fold(Money::zero(currency), |acc, a| acc.checked_add(a.discount))?;
if total_discount.minor > cart_subtotal.minor && !applications.is_empty() {
    let mut remaining = cart_subtotal.minor;
    for app in &mut applications {
        let take = app.discount.minor.min(remaining);
        app.discount = Money::new(take, currency);
        remaining -= take;
    }
    applications.retain(|a| !a.discount.is_zero());
}
```

And stackable branch should simply push (no running total skip):

```rust
} else if !has_exclusive {
    applications.push(PromotionApplication {
        promotion_id: promo.id.clone(),
        discount,
    });
}
```

## Hidden test
- `task-out/hidden/target/crates/depot-catalog/tests/hidden_01.rs`
- Covers: inclusive min-subtotal boundary, stacked discounts never exceeding subtotal, and order-independence of total stacked discount.

## Verification performed
- Hidden test passes on clean reference, fails with planted bugs.
- `cargo test -p depot-catalog` passes with planted bugs (existing tests still green).
- `cargo build -p depot-catalog` clean (no warnings).
- `cargo build --workspace` green.

## Task 02 maintainer notes
`InventoryService::reserve` in `target/crates/depot-inventory/src/service.rs` sweeps, reads availability
(`self.available`) and inserts the reservation under three separate lock acquisitions (check-then-act).
Fix: do sweep, availability check and insert under one `self.lock()` guard (solutions/02.patch).

## Task 03 maintainer notes

## Bugs planted

### 1) Invalid transition accepted: `Shipped -> Paid`

- **File:** `target/crates/depot-orders/src/state.rs`
- **Location:** `can_transition` (around line ~129 in current source)
- **Planted change:** added `|| (from == OrderState::Shipped && to == OrderState::Paid)` so `can_transition` returns `true` for that invalid pair even though `allowed_transitions(Shipped)` still correctly lists only `[Delivered, Returned]`.
- **Why subtle:** `allowed_transitions`/the transition table remain correct; existing state tests assert the table and exercise happy-path/other invalid transitions. Only code paths that call `can_transition`/`OrderTransition::new` for `Shipped -> Paid` observe it.
- **Fix:** remove the extra disjunction; `can_transition` should be `allowed_transitions(from).contains(&to)`.

### 2) Refund ignores line discount on returned lines

- **File:** `target/crates/depot-orders/src/returns.rs`
- **Location:** `compute_refund`, in the per-line accumulation loop (around the `net` calculation).
- **Planted change:** `let net = l.gross().minor;` instead of `let net = l.net_before_restocking().minor;`. This makes `line_discount_total` become 0, `merchandise_net` equal gross, and restocking fees compute on undiscounted gross.
- **Why subtle:** existing `split_returns_tests::test_return_and_refund_flow` uses a line with `line_discount_bps = 0`, so gross == net and the bug is invisible. The bug manifests only when returned lines carry a line discount.
- **Fix:** restore `let net = l.net_before_restocking().minor;` so merchandise net and restocking fee are based on discounted line amount.

## Hidden tests

`task-out/hidden/target/crates/depot-orders/tests/hidden_03.rs`

- `shipped_cannot_transition_to_paid`: asserts `can_transition` is false and `OrderStateMachine::transition` returns `DomainError::InvalidTransition`.
- `cancelled_cannot_transition_to_placed`: same shape for a terminal->open invalid transition (defensive; planted state bug only opens Shipped->Paid, but correct behavior must reject this too).
- `partial_return_refund_respects_line_discount_and_restocking`: seller-fault partial return of discounted line; checks gross/line_discount/merchandise_net/restocking/refundable.
- `partial_return_refund_respects_line_discount_with_restocking`: remorse partial return with 15% restocking on discounted merchandise net.

## Verification performed

- `cargo test -p depot-orders` on clean reference: all existing tests pass, hidden_03 passes.
- After planting bugs: `cargo test -p depot-orders` existing tests still pass (34 passed, 0 failed across unit/integration/doc targets); hidden_03 fails 3 tests (both refund tests + shipped->paid). `cancelled_cannot_transition_to_placed` still passes because only Shipped->Paid was opened; hidden test keeps it as a guardrail.
- `cargo build --workspace` green; no warnings emitted by `depot-orders`.

## Task 04 maintainer notes

## Bug location

- `target/crates/depot-billing/src/report.rs`, `push_csv_field`

## Root cause

`needs_quotes` only checks for `,` and `"`. It omits `\n` and `\r`, so fields containing line breaks are written raw into the CSV output, splitting a single logical row across physical lines.

## Fix

Restore the RFC 4180 line-break checks in `push_csv_field`:

```rust
fn push_csv_field(out: &mut String, field: &str) {
    let needs_quotes = field.contains(',')
        || field.contains('"')
        || field.contains('\n')
        || field.contains('\r');
    if !needs_quotes {
        out.push_str(field);
        return;
    }
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push('"');
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out.push('"');
}
```

## Verification

Hidden test: `task-out/hidden/target/crates/depot-billing/tests/hidden_04.rs`

- Passes on the original (correct) code.
- Fails on the planted bug (missing `\n`/`\r` quoting): exported rows are split/malformed and values do not round-trip through an RFC4180 parser.
- `cargo test -p depot-billing` remains green on the planted bug (existing tests cover commas and quotes, not line breaks).

## Bug

`Parcel::volumetric_weight_grams` in `target/crates/depot-shipping/src/parcel.rs` computes the volumetric weight as `ceil(cm3 * 1000 / divisor)` but does not round the result up to the next 100 g as required by carrier billing rules.

## Location

- `target/crates/depot-shipping/src/parcel.rs`, `volumetric_weight_grams`

## Fix

After computing the ceiling-divided gram value, round up to the next 100 g:

```rust
let grams = (cm3 * 1000).div_ceil(divisor as u128);
let grams = ((grams + 99) / 100) * 100;
u32::try_from(grams).map_err(|_| DomainError::invalid("volumetric_weight", "overflow"))
```

`billable_weight` already returns `max(actual, volumetric)` and will pick up the corrected volumetric value automatically. No other source changes required.

## Verification

- `cargo test -p depot-shipping` — all existing tests pass (their inputs produce values already on 100 g boundaries or where the exact ceil matches).
- Hidden `hidden_05.rs` asserts: 31×20×15 cm @ divisor 5000 => 1900 g (raw 1860 rounds up), exact 100 g boundary unchanged, and `billable_weight` reflects the rounded volumetric. Fails on buggy base, passes after fix.
## Task 06 — TTL cache expiry boundary + LRU recency

## Bugs

### 1. Expiry boundary is exclusive instead of inclusive
- **File**: `target/crates/depot-store/src/cache.rs`
- **Location**: `TtlLruCache::is_key_expired`
- **Bug**: compares with `now.millis() > e.expires_at.millis()`, so an entry whose `expires_at == now` is still considered live. The documented/expected contract is "expired when `now >= expires_at`".
- **Fix**: change `>` to `>=`:
  ```rust
  fn is_key_expired(&self, key: &K, now: Timestamp) -> bool {
      self.entries
          .get(key)
          .map(|e| now.millis() >= e.expires_at.millis())
          .unwrap_or(false)
  }
  ```
  Note: `is_expired()` (used by `purge_expired`/`len`) already uses `>=`; the bug is the duplicate/inconsistent comparison in `is_key_expired` which is used by `get`, `peek`, `contains`, and `entry_snapshot`.

### 2. `get()` does not refresh LRU recency after the first access
- **File**: `target/crates/depot-store/src/cache.rs`
- **Location**: `TtlLruCache::get`
- **Bug**: `last_accessed_at` is updated only when it still equals `inserted_at` (`if entry.last_accessed_at == entry.inserted_at { entry.last_accessed_at = now; }`). The first `get` refreshes recency; subsequent `get`s do not, so a repeatedly-read entry can keep a stale access timestamp and be evicted ahead of a truly less-recently-used entry.
- **Fix**: always refresh recency on hit:
  ```rust
  if let Some(entry) = self.entries.get_mut(key) {
      entry.last_accessed_at = now;
      self.stats.hits += 1;
      Some(entry.value.clone())
  } else {
      self.stats.misses += 1;
      None
  }
  ```

## Hidden test
- `task-out/hidden/target/crates/depot-store/tests/hidden_06.rs` (mirrors `target/crates/depot-store/tests/hidden_06.rs`)
- `expiry_boundary_is_inclusive`: inserts with TTL 100ms; asserts `peek`/`contains`/`get` miss at exactly `expires_at` and `len == 0`.
- `get_refreshes_lru_recency`: capacity-2 cache; accesses key `a` twice, inserts `c`, asserts `b` (true LRU) was evicted while `a` and `c` remain.

## Verification
- On correct baseline: hidden_06 passes (2/2).
- With bugs planted: `cargo test -p depot-store` passes all existing tests (8 lib + 30 integration = 38 tests across repository_cache/json_csv/query_migration_store/idempotency_outbox), `cargo build --workspace` clean for depot-store; hidden_06 fails 2/2.

## Task 07 maintainer notes

## Bug

`check_permit` in `target/crates/depot-auth/src/rbac.rs` evaluates permissions in the wrong order for inherited wildcard grants. It iterates granted roles/effective permissions first; when it finds a matching allow, it only applies an explicit deny if the matching permission is granted directly on that role (`directly_granted`). If the allow comes through role inheritance (e.g. child inherits `orders:*` from parent and caller denies `orders:refund`), the deny is skipped and the function returns `allowed: true`.

The existing `rbac_deny_overrides` test covers a direct grant on the same role, so it stays green.

## Fix

Restore deny-overrides precedence: check `denied_permissions` against `target` before granting any matching allow. The deny branch should return `allowed: false` with the matched deny permission and `matched_role: None`.

Concretely, in `check_permit`:

1. Loop over `denied_permissions`; if any grants `target`, return denied immediately.
2. Then loop over granted roles/effective permissions; return first allow.
3. Return default denied decision.

## Hidden check

`task-out/hidden/target/crates/depot-auth/tests/hidden_07.rs` asserts:

- explicit deny on `orders:refund` overrides `orders:*` inherited from a parent role;
- same override holds through a multi-level inheritance chain;
- non-denied sibling actions remain allowed.

The check passes on the reference implementation and fails on the planted bug.

## Task 08 maintainer notes
Bug: `iso_week_from_day_index` in `target/crates/depot-reporting/src/buckets.rs` derives week 1 from the
*calendar* year of the date instead of the ISO year of the week's Thursday, and only patches up the
"week < 1" case (so late-December dates that belong to week 1 of the next year come out as week 53/54 of
the old year). Fix: take `iso_year` from `civil_from_days(thursday)` and compute week 1 relative to
4 January of that ISO year (see solutions/08.patch).

## Task 09 maintainer notes
`target/crates/depot-scheduler/src/cron.rs`, field-part parser: (1) stepped values start at the field
minimum instead of `range_start` (planted), (2) `v/step` is treated as the single value `v` instead of
`v-max/step` (gap in the original code). See solutions/09.patch.

## Task 10 maintainer notes
`target/crates/depot-api/src/request.rs`: base checks `chunk_size > max_body_bytes` per chunk (planted; correct
is the cumulative `body.len() + chunk_size`), and parses trailers but discards them. Solution adds
`Request::trailers: Headers`, threads it through `read_body`/`read_chunked_body`, and rejects a fixed list of
forbidden trailer fields. See solutions/10.patch.
