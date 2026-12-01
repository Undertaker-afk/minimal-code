//! depot-orders: order lifecycle management for the depot warehouse fulfillment service.
//!
//! # Modules
//! - `model` — Order, OrderLine, CustomerAddress
//! - `state` — Order state machine with explicit transition table and history
//! - `cart` — Shopping cart: add/remove/update qty, merge, line totals with Money
//! - `totals` — Subtotal, line discounts, order-level discounts, tax (bps per category), rounding
//! - `split` — Split an order into shipments by warehouse availability map
//! - `returns` — RMA/return requests, restocking fee, refund amount computation
//! - `search` — Order search/filter by status, customer, date range, totals; sorting; Page
//! - `events` — Domain events emitted on state transitions
//!
//! ## Design notes
//! - All amounts use `Money` from `depot-core` (minor units, no f64).
//! - State transitions are validated against an explicit table; each transition records a `Timestamp`.
//! - `DomainError`/`DomainResult` from `depot-core` for all errors.
//! - No `unsafe`, no `todo!`, no `unimplemented!()`.
//! - `Clock` from `depot-core` should be used for `now()` where applicable.

pub mod model;
pub mod state;
pub mod cart;
pub mod totals;
pub mod split;
pub mod returns;
pub mod search;
pub mod events;

pub use model::{CustomerAddress, Order, OrderLine};
pub use state::{OrderState, OrderStateMachine};
pub use cart::{Cart, CartItem};
pub use totals::{OrderTotals, LineTotals, tax_bps};
pub use split::{SplitResult, split_order};
pub use returns::{ReturnRequest, ReturnLine, RefundCalc};
pub use search::{OrderSearch, PageOrderSearch};
pub use events::{OrderEvent, OrderEventKind};