//! Stock position calculations: on-hand, allocated, and available quantities.
//!
//! Positions are derived from the append-only ledger (on-hand) and the reservation
//! store (allocated). Available is `on_hand - allocated` and never reported below
//! zero for reservation decisions.

use crate::ledger::{StockLedger, StockKey};
use crate::location::LocationCode;
use crate::reservation::ReservationStore;
use depot_core::{DomainError, DomainResult, Sku, Timestamp};
use std::collections::BTreeMap;

/// Computed stock position for a SKU at a location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockPosition {
    /// Physical units on hand per the ledger.
    pub on_hand: i64,
    /// Units allocated to active reservations.
    pub allocated: i64,
    /// Units available for new reservations: `max(on_hand - allocated, 0)`.
    pub available: i64,
}

impl StockPosition {
    /// Builds a position from on-hand and allocated counts.
    pub fn new(on_hand: i64, allocated: i64) -> DomainResult<Self> {
        if on_hand < 0 {
            return Err(DomainError::invalid("on_hand", "must not be negative"));
        }
        if allocated < 0 {
            return Err(DomainError::invalid("allocated", "must not be negative"));
        }
        let available = (on_hand - allocated).max(0);
        Ok(Self {
            on_hand,
            allocated,
            available,
        })
    }

    /// Zero position.
    pub fn zero() -> Self {
        Self {
            on_hand: 0,
            allocated: 0,
            available: 0,
        }
    }

    /// Whether there is any available stock.
    pub fn has_available(&self, qty: i64) -> bool {
        qty > 0 && self.available >= qty
    }
}

/// Available stock summary for a SKU across locations or at a single location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableStock {
    /// The SKU.
    pub sku: Sku,
    /// Optional location scope; `None` means aggregated across locations.
    pub location: Option<LocationCode>,
    /// On-hand units in scope.
    pub on_hand: i64,
    /// Allocated units in scope.
    pub allocated: i64,
    /// Available units in scope.
    pub available: i64,
}

impl AvailableStock {
    /// Creates an available stock summary.
    pub fn new(
        sku: Sku,
        location: Option<LocationCode>,
        on_hand: i64,
        allocated: i64,
    ) -> DomainResult<Self> {
        if on_hand < 0 {
            return Err(DomainError::invalid("on_hand", "must not be negative"));
        }
        if allocated < 0 {
            return Err(DomainError::invalid("allocated", "must not be negative"));
        }
        Ok(Self {
            sku,
            location,
            on_hand,
            allocated,
            available: (on_hand - allocated).max(0),
        })
    }
}

/// A materialized view of stock positions keyed by `(sku, location)`.
///
/// This is a pure calculation snapshot; callers build it from ledger balances and
/// reservation allocations.
#[derive(Debug, Clone, Default)]
pub struct StockBook {
    positions: BTreeMap<StockKey, StockPosition>,
}

impl StockBook {
    /// Creates an empty stock book.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds the stock book from on-hand balances and allocation totals.
    ///
    /// Keys present in either map are included. Allocations without on-hand are
    /// represented with `on_hand = 0` (available becomes 0).
    pub fn rebuild(
        on_hand_by_key: &BTreeMap<StockKey, i64>,
        allocated_by_key: &BTreeMap<StockKey, i64>,
    ) -> DomainResult<Self> {
        let mut positions = BTreeMap::new();
        let mut keys: Vec<StockKey> = on_hand_by_key.keys().cloned().collect();
        for k in allocated_by_key.keys() {
            if !on_hand_by_key.contains_key(k) {
                keys.push(k.clone());
            }
        }
        keys.sort();
        keys.dedup();
        for key in keys {
            let on_hand = on_hand_by_key.get(&key).copied().unwrap_or(0);
            let allocated = allocated_by_key.get(&key).copied().unwrap_or(0);
            let pos = StockPosition::new(on_hand.max(0), allocated.max(0))?;
            positions.insert(key, pos);
        }
        Ok(Self { positions })
    }

    /// Inserts or replaces a position.
    pub fn set(&mut self, key: StockKey, position: StockPosition) {
        self.positions.insert(key, position);
    }

    /// Gets a position by key.
    pub fn get(&self, key: &StockKey) -> Option<&StockPosition> {
        self.positions.get(key)
    }

    /// Gets position for SKU at location, returning zero if absent.
    pub fn position(&self, sku: &Sku, location: &LocationCode) -> StockPosition {
        let key = StockKey::new(sku.clone(), location.clone());
        self.positions.get(&key).copied().unwrap_or_else(StockPosition::zero)
    }

    /// Returns available stock for a SKU at a location.
    pub fn available_at(&self, sku: &Sku, location: &LocationCode) -> DomainResult<AvailableStock> {
        let pos = self.position(sku, location);
        AvailableStock::new(sku.clone(), Some(location.clone()), pos.on_hand, pos.allocated)
    }

    /// Aggregates available stock for a SKU across all locations.
    pub fn available_total(&self, sku: &Sku) -> DomainResult<AvailableStock> {
        let mut on_hand = 0i64;
        let mut allocated = 0i64;
        for (key, pos) in &self.positions {
            if &key.sku == sku {
                on_hand += pos.on_hand;
                allocated += pos.allocated;
            }
        }
        AvailableStock::new(sku.clone(), None, on_hand, allocated)
    }

    /// Returns all positions for a SKU.
    pub fn positions_for_sku(&self, sku: &Sku) -> Vec<(LocationCode, StockPosition)> {
        self.positions
            .iter()
            .filter(|(k, _)| &k.sku == sku)
            .map(|(k, p)| (k.location.clone(), *p))
            .collect()
    }

    /// Iterates all positions.
    pub fn iter(&self) -> impl Iterator<Item = (&StockKey, &StockPosition)> {
        self.positions.iter()
    }

    /// Number of keys tracked.
    pub fn len(&self) -> usize {
        self.positions.len()
    }

    /// Whether the book is empty.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
}


/// Computes a [`StockBook`] from ledger on-hand balances and reservation allocations.
///
/// Uses current allocation totals from `reservations` (pending+confirmed). Callers may sweep expirations first.
pub fn compute_stock_book(
    ledger: &StockLedger,
    reservations: &ReservationStore,
    _now: Timestamp,
) -> StockBook {
    let on_hand_by_key = ledger.balances().clone();
    let allocated_by_key = reservations.allocated_by_key();
    StockBook::rebuild(&on_hand_by_key, &allocated_by_key).unwrap_or_else(|_| StockBook::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::LocationCode;

    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }
    fn loc(s: &str) -> LocationCode {
        LocationCode::parse(s).unwrap()
    }

    #[test]
    fn position_available_clamps_to_zero() {
        let pos = StockPosition::new(5, 8).unwrap();
        assert_eq!(pos.available, 0);
        assert!(!pos.has_available(1));
    }

    #[test]
    fn stock_book_rebuild_and_aggregate() {
        let mut on_hand = BTreeMap::new();
        let mut alloc = BTreeMap::new();
        let k1 = StockKey::new(sku("SKU-1"), loc("WH-1/A/01/R1/B1"));
        let k2 = StockKey::new(sku("SKU-1"), loc("WH-1/A/01/R1/B2"));
        on_hand.insert(k1.clone(), 10);
        on_hand.insert(k2.clone(), 5);
        alloc.insert(k1.clone(), 3);
        let book = StockBook::rebuild(&on_hand, &alloc).unwrap();
        assert_eq!(book.position(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")).available, 7);
        let total = book.available_total(&sku("SKU-1")).unwrap();
        assert_eq!(total.on_hand, 15);
        assert_eq!(total.allocated, 3);
        assert_eq!(total.available, 12);
    }
}
