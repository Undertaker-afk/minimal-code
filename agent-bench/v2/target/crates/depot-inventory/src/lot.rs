//! Lot/batch tracking with expiry dates and FEFO picking.
//!
//! Tracks lots (batches) keyed by lot id per SKU+location. FEFO (First Expired,
//! First Out) ordering guides picking when lots are specified. Every movement may
//! carry an optional lot_id; the lot ledger records quantities and expiry dates.

use crate::location::LocationCode;
use depot_core::{DomainError, DomainResult, Sku, Timestamp};
use std::collections::BTreeMap;
use std::fmt;

/// Unique lot/batch identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LotId(String);

impl LotId {
    /// Creates a new lot id.
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// Returns the raw id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A tracked lot/batch with manufacturing and expiry dates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lot {
    /// Unique lot identifier.
    pub id: LotId,
    /// The SKU this lot belongs to.
    pub sku: Sku,
    /// Quantity in this lot.
    pub qty: i64,
    /// Manufacturing timestamp (ms since epoch).
    pub manufactured_at: Timestamp,
    /// Expiry timestamp (ms since epoch). Must be > manufactured_at.
    pub expires_at: Timestamp,
    /// Location this lot is stored at.
    pub location: LocationCode,
    /// Movement ids that have drawn from this lot (for traceability).
    pub movement_ids: Vec<String>,
}

impl Lot {
    /// Creates a new lot. `qty` must be > 0; `expires_at` must be > `manufactured_at`.
    pub fn new(
        id: impl Into<LotId>,
        sku: Sku,
        qty: i64,
        manufactured_at: Timestamp,
        expires_at: Timestamp,
        location: LocationCode,
    ) -> DomainResult<Self> {
        let id = id.into();
        depot_core::validate::positive("qty", qty)?;
        if expires_at.millis() <= manufactured_at.millis() {
            return Err(DomainError::invalid(
                "expires_at",
                "must be after manufactured_at",
            ));
        }
        Ok(Self {
            id,
            sku,
            qty,
            manufactured_at,
            expires_at,
            location,
            movement_ids: Vec::new(),
        })
    }

    /// Returns true if the lot has expired at the given timestamp.
    pub fn is_expired_at(&self, now: Timestamp) -> bool {
        now.millis() >= self.expires_at.millis()
    }

    /// Returns the remaining quantity after `drawn` has been subtracted (clamped to 0).
    pub fn remaining_after(&self, drawn: i64) -> i64 {
        (self.qty - drawn).max(0)
    }

    /// Returns a reference to the lot's expiry timestamp.
    pub fn expires_at(&self) -> Timestamp {
        self.expires_at
    }

    /// Returns the manufacturing timestamp.
    pub fn manufactured_at(&self) -> Timestamp {
        self.manufactured_at
    }
}

impl fmt::Display for Lot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Lot{{id={} sku={} qty={} mfg={} exp={} loc={}}}",
            self.id, self.sku, self.qty, self.manufactured_at, self.expires_at, self.location
        )
    }
}

/// Tracks all lots in the system and provides FEFO ordering.
#[derive(Debug, Clone, Default)]
pub struct LotLedger {
    lots: BTreeMap<String, Lot>,
}

impl LotLedger {
    /// Creates an empty lot ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a new lot, rejecting duplicates.
    pub fn insert(&mut self, lot: Lot) -> DomainResult<()> {
        let id = lot.id.as_str().to_owned();
        if self.lots.contains_key(&id) {
            return Err(DomainError::Conflict(format!("duplicate lot id {id}")));
        }
        self.lots.insert(id, lot);
        Ok(())
    }

    /// Gets a lot by id.
    pub fn get(&self, id: &LotId) -> Option<&Lot> {
        self.lots.get(id.as_str())
    }

    /// Gets a mutable lot by id.
    pub fn get_mut(&mut self, id: &LotId) -> Option<&mut Lot> {
        self.lots.get_mut(id.as_str())
    }

    /// Removes a lot.
    pub fn remove(&mut self, id: &LotId) -> Option<Lot> {
        self.lots.remove(id.as_str())
    }

    /// Returns all lots for a given SKU.
    pub fn lots_for_sku(&self, sku: &Sku) -> Vec<&Lot> {
        self.lots
            .values()
            .filter(|l| &l.sku == sku)
            .collect()
    }

    /// Returns all lots for a given SKU at a specific location.
    pub fn lots_for_sku_location(&self, sku: &Sku, location: &LocationCode) -> Vec<&Lot> {
        self.lots
            .values()
            .filter(|l| &l.sku == sku && &l.location == location)
            .collect()
    }

    /// Returns lots for a given SKU in FEFO order (expired first, then by earliest expiry).
    /// Takes the current timestamp to determine "expired" status.
    pub fn fefo_order_for_sku(&self, sku: &Sku, now: Timestamp) -> Vec<Lot> {
        let mut result: Vec<Lot> = self
            .lots_for_sku(sku)
            .into_iter()
            .cloned()
            .collect();
        result.sort_by(|a, b| {
            let a_expired = a.is_expired_at(now);
            let b_expired = b.is_expired_at(now);
            match (a_expired, b_expired) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                (true, true) => a.expires_at.cmp(&b.expires_at),
                (false, false) => a.expires_at.cmp(&b.expires_at),
            }
        });
        result
    }

    /// Available quantity across all lots for a SKU+location.
    pub fn available_qty_for_sku_location(&self, sku: &Sku, location: &LocationCode) -> i64 {
        self.lots_for_sku_location(sku, location)
            .iter()
            .map(|l| l.qty)
            .sum()
    }

    /// Records that `drawn` units were taken from a lot. Fails if not enough quantity.
    /// Returns remaining quantity in the lot after draw.
    pub fn draw_from_lot(&mut self, lot_id: &LotId, drawn: i64) -> DomainResult<i64> {
        depot_core::validate::positive("drawn", drawn)?;
        let key = lot_id.as_str();
        let lot = self
            .lots
            .get_mut(key)
            .ok_or_else(|| DomainError::not_found("lot", lot_id.to_string()))?;
        if drawn > lot.qty {
            return Err(DomainError::InsufficientStock {
                sku: lot.sku.to_string(),
                requested: drawn,
                available: lot.qty,
            });
        }
        lot.qty -= drawn;
        let remaining = lot.qty;
        if remaining == 0 {
            self.lots.remove(key);
        }
        Ok(remaining)
    }

    /// Allocate `qty` units from the FEFO-ordered lots for `sku` at `location`.
    /// Uses the provided `now` timestamp to determine expiry ordering.
    /// Returns a map of lot_id -> quantity drawn, or InsufficientStock if not enough.
    pub fn allocate_from_fefo(
        &mut self,
        sku: &Sku,
        qty: i64,
        location: &LocationCode,
        now: Timestamp,
    ) -> DomainResult<BTreeMap<LotId, i64>> {
        depot_core::validate::positive("qty", qty)?;
        let fefo_lots = self.fefo_order_for_sku(sku, now);
        // Filter to matching location only
        let fefo_lots: Vec<Lot> = fefo_lots
            .into_iter()
            .filter(|l| &l.location == location)
            .collect();

        let total_available: i64 = fefo_lots.iter().map(|l| l.qty).sum();
        if total_available < qty {
            return Err(DomainError::InsufficientStock {
                sku: sku.to_string(),
                requested: qty,
                available: total_available,
            });
        }

        let mut remaining = qty;
        let mut allocation: BTreeMap<LotId, i64> = BTreeMap::new();
        for lot in fefo_lots {
            if remaining <= 0 {
                break;
            }
            let drawn = lot.qty.min(remaining);
            let lot_id = lot.id.clone();
            self.draw_from_lot(&lot_id, drawn)?;
            allocation.insert(lot_id, drawn);
            remaining -= drawn;
        }

        if remaining > 0 {
            return Err(DomainError::InsufficientStock {
                sku: sku.to_string(),
                requested: qty,
                available: self.available_qty_for_sku_location(sku, location),
            });
        }
        Ok(allocation)
    }

    /// Returns all lot ids in the ledger.
    pub fn lot_ids(&self) -> Vec<LotId> {
        self.lots.keys().map(|k| LotId::new(k.clone())).collect()
    }

    /// Returns total quantity across all lots.
    pub fn total_qty(&self) -> i64 {
        self.lots.values().map(|l| l.qty).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::LocationCode;
    use depot_core::Sku;

    fn loc(code: &str) -> LocationCode {
        LocationCode::parse(code).unwrap()
    }

    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn lot_creation_validates() {
        let l = Lot::new(
            LotId::new("L1"),
            sku("SKU-1"),
            10,
            ts(100),
            ts(200),
            loc("WH-1/A/01/R1/B1"),
        )
        .unwrap();
        assert_eq!(l.qty, 10);
        assert!(!l.is_expired_at(ts(199)));
        assert!(l.is_expired_at(ts(200)));
        assert!(l.is_expired_at(ts(201)));
    }

    #[test]
    fn lot_rejects_bad_dates() {
        let err = Lot::new(
            LotId::new("L1"),
            sku("SKU-1"),
            10,
            ts(200),
            ts(100),
            loc("WH-1/A/01/R1/B1"),
        )
        .unwrap_err();
        match err {
            DomainError::Invalid { field, .. } => assert_eq!(field, "expires_at"),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn fefo_orders_by_expiry() {
        let mut ledger = LotLedger::new();
        ledger
            .insert(
                Lot::new(
                    LotId::new("L2"),
                    sku("SKU-1"),
                    5,
                    ts(0),
                    ts(3000),
                    loc("WH-1/A/01/R1/B1"),
                )
                .unwrap(),
            )
            .unwrap();
        ledger
            .insert(
                Lot::new(
                    LotId::new("L1"),
                    sku("SKU-1"),
                    5,
                    ts(0),
                    ts(2000),
                    loc("WH-1/A/01/R1/B1"),
                )
                .unwrap(),
            )
            .unwrap();
        let fefo = ledger.fefo_order_for_sku(&sku("SKU-1"), ts(1000));
        assert_eq!(fefo[0].id.as_str(), "L1");
        assert_eq!(fefo[1].id.as_str(), "L2");
    }

    #[test]
    fn allocate_from_fefo_draws_in_order() {
        let mut ledger = LotLedger::new();
        ledger
            .insert(
                Lot::new(
                    LotId::new("L1"),
                    sku("SKU-1"),
                    3,
                    ts(0),
                    ts(2000),
                    loc("WH-1/A/01/R1/B1"),
                )
                .unwrap(),
            )
            .unwrap();
        ledger
            .insert(
                Lot::new(
                    LotId::new("L2"),
                    sku("SKU-1"),
                    5,
                    ts(0),
                    ts(3000),
                    loc("WH-1/A/01/R1/B1"),
                )
                .unwrap(),
            )
            .unwrap();
        let alloc = ledger
            .allocate_from_fefo(&sku("SKU-1"), 6, &loc("WH-1/A/01/R1/B1"), ts(1000))
            .unwrap();
        assert_eq!(alloc.get(&LotId::new("L1")), Some(&3));
        assert_eq!(alloc.get(&LotId::new("L2")), Some(&3));
        assert_eq!(
            ledger.available_qty_for_sku_location(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")),
            2
        );
    }

    #[test]
    fn allocate_from_fefo_insufficient() {
        let mut ledger = LotLedger::new();
        ledger
            .insert(
                Lot::new(
                    LotId::new("L1"),
                    sku("SKU-1"),
                    2,
                    ts(0),
                    ts(2000),
                    loc("WH-1/A/01/R1/B1"),
                )
                .unwrap(),
            )
            .unwrap();
        let err = ledger
            .allocate_from_fefo(&sku("SKU-1"), 5, &loc("WH-1/A/01/R1/B1"), ts(1000))
            .unwrap_err();
        match err {
            DomainError::InsufficientStock {
                requested,
                available,
                ..
            } => {
                assert_eq!(requested, 5);
                assert_eq!(available, 2);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}
