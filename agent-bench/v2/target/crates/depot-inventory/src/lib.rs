//! # depot-inventory
//!
//! Inventory and warehouse stock management for the depot fulfillment service.
//!
//! This crate provides a coherent, deterministic model for tracking physical stock
//! across warehouses and locations, reserving inventory for orders, recording
//! stock movements in an append-only ledger, performing cycle counts, tracking
//! lot/batch expiry with FEFO picking, generating pick lists, and computing
//! replenishment suggestions.
//!
//! ## Module structure
//!
//! - [`location`] — Warehouse and location model: zone/aisle/rack/bin codes with
//!   deterministic parse/format and validation.
//! - [`ledger`] — Append-only stock movement ledger (receipt, pick, adjust,
//!   transfer) with per-(SKU, location) running balances.
//! - [`stock`] — On-hand / allocated / available stock calculations and snapshot
//!   types used by reservation and picking flows.
//! - [`reservation`] — Order reservations with expiry, release, confirmation, and
//!   clock-driven expiry sweeping.
//! - [`lot`] — Lot/batch tracking with expiry dates and FEFO (first-expiry,
//!   first-out) candidate selection.
//! - [`cycle_count`] — Cycle count sessions, variance computation, and approval
//!   that applies inventory adjustments through the ledger.
//! - [`replenishment`] — Reorder point, safety stock, and EOQ-style replenishment
//!   suggestions derived from demand history.
//! - [`picking`] — Pick-list generation that groups lines by zone and walks
//!   locations in deterministic warehouse order.
//! - [`service`] — [`InventoryService`], a thread-safe façade over the inventory
//!   state using `Arc<Mutex<_>>` so concurrent reservations cannot oversell.
//!
//! ## Design notes
//!
//! - All monetary-like quantities in this domain are counts/units (`i64`); money
//!   amounts use [`depot_core::Money`] where applicable. No `f64` is used for
//!   money.
//! - Errors are reported as [`depot_core::DomainError`] / [`depot_core::DomainResult`];
//! - Time-dependent behavior accepts a [`depot_core::Clock`] or [`depot_core::Timestamp`]
//!   so logic stays deterministic in tests.
//! - The crate has no dependencies beyond `depot-core` and `std`.

pub mod cycle_count;
pub mod ledger;
pub mod location;
pub mod lot;
pub mod picking;
pub mod replenishment;
pub mod reservation;
pub mod service;
pub mod stock;

pub use cycle_count::{
    CountLine, CountSession, CountSessionStatus, CountVariance,
};
pub use ledger::{Movement, MovementId, MovementKind, StockKey, StockLedger};
pub use location::{AisleCode, BinCode, Location, LocationCode, RackCode, Warehouse, ZoneCode};
pub use lot::{Lot, LotId, LotLedger};
pub use picking::{PickLine, PickList, Picker};
pub use replenishment::{
    DemandHistory, DemandSample, EoqInput, EoqRecommendation, ReorderPolicy, ReplenishmentPlanner,
};
pub use reservation::{Reservation, ReservationId, ReservationStatus, ReservationStore};
pub use service::{InventoryService, InventorySnapshot};
pub use stock::{AvailableStock, StockBook, StockPosition};