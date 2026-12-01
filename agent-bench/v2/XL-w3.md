# Worker w3 — crate `depot-orders`

Your crate: `target/crates/depot-orders/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Order lifecycle. Modules: order model (Order, OrderLine, addresses, customer ref), state machine (Draft -> Placed -> Paid -> Picking -> Packed -> Shipped -> Delivered, plus Cancelled/Returned/Refunded with explicit allowed-transition table and history of transitions with Timestamps), cart (add/remove/update qty, merge carts, line totals with Money), totals (subtotal, line discounts, order-level discounts, tax handed in as a rate in bps per line category, rounding rules), split fulfillment (split an order into shipments by warehouse availability map passed in), returns/RMA (return requests, reasons, restocking fee, refund amount computation), order search/filter (by status, customer, date range, totals; sorting; Page), order events (domain events emitted on transitions, an in-memory event bus with subscribers), an idempotency guard for PlaceOrder keyed by client request id, and an OrderService facade.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
