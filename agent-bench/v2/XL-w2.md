# Worker w2 — crate `depot-inventory`

Your crate: `target/crates/depot-inventory/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Inventory & warehouse stock. Modules: warehouse + location model (zone/aisle/rack/bin codes, parse/format), stock ledger (append-only movements: receipt, pick, adjust, transfer, with running balances per sku+location), on-hand/allocated/available calculation, reservations (reserve for order with expiry Timestamp, release, confirm, expire sweeping via Clock), lot/batch tracking with expiry dates and FEFO picking, cycle counts (count sessions, variance computation, approval applies adjustments), reorder point / safety stock / EOQ-style replenishment suggestions from demand history, pick-list generation (group lines by zone, walk order by location), a thread-safe InventoryService using std::sync::Mutex/Arc so concurrent reservations cannot oversell (include a test with std::thread).

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
