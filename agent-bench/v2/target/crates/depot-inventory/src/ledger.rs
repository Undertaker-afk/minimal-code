//! Append-only stock movement ledger.
//!
//! The ledger records every stock mutation as an immutable [`Movement`]. Running
//! balances are derived per `(sku, location)` key. The ledger is the source of
//! truth for on-hand quantities; reservation/allocation state is tracked
//! separately in [`crate::reservation`] and combined in [`crate::stock`].

use crate::location::LocationCode;
use depot_core::{DomainError, DomainResult, Sku, Timestamp};
use std::collections::BTreeMap;
use std::fmt;

/// Unique movement identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MovementId(String);

impl MovementId {
    /// Creates a movement id.
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// Returns the raw id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MovementId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The kind of stock movement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MovementKind {
    /// Stock received into a location.
    Receipt {
        /// Source reference (PO, ASN, return id).
        reference: String,
    },
    /// Stock picked/shipped out of a location.
    Pick {
        /// Order or pick reference.
        reference: String,
    },
    /// Manual or system adjustment (positive or negative delta encoded in qty sign).
    Adjust {
        /// Reason code / description.
        reason: String,
    },
    /// Transfer between two locations. Recorded as two movements sharing a transfer id:
    /// an outbound negative/positive pair represented as separate ledger entries.
    TransferOut {
        /// Transfer group id.
        transfer_id: String,
        /// Destination location.
        to: LocationCode,
    },
    /// Transfer inbound leg.
    TransferIn {
        /// Transfer group id.
        transfer_id: String,
        /// Source location.
        from: LocationCode,
    },
}

impl MovementKind {
    /// A short machine label for reporting.
    pub fn label(&self) -> &'static str {
        match self {
            MovementKind::Receipt { .. } => "receipt",
            MovementKind::Pick { .. } => "pick",
            MovementKind::Adjust { .. } => "adjust",
            MovementKind::TransferOut { .. } => "transfer_out",
            MovementKind::TransferIn { .. } => "transfer_in",
        }
    }
}

/// An immutable stock movement record.
///
/// `qty` is always positive; the semantic direction is determined by
/// [`MovementKind`]. For adjustments, use [`Movement::adjustment`] which
/// carries a signed delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Movement {
    id: MovementId,
    sku: Sku,
    location: LocationCode,
    kind: MovementKind,
    /// Positive magnitude for receipt/pick/transfer legs; signed for adjustments.
    qty: i64,
    at: Timestamp,
    note: Option<String>,
    lot_id: Option<String>,
}

impl Movement {
    /// Constructs a receipt movement. `qty` must be > 0.
    pub fn receipt(
        id: impl Into<MovementId>,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<Self> {
        depot_core::validate::positive("qty", qty)?;
        let reference = reference.into();
        depot_core::validate::non_empty("reference", &reference)?;
        Ok(Self {
            id: id.into(),
            sku,
            location,
            kind: MovementKind::Receipt { reference },
            qty,
            at,
            note: None,
            lot_id: None,
        })
    }

    /// Constructs a pick movement. `qty` must be > 0.
    pub fn pick(
        id: impl Into<MovementId>,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<Self> {
        depot_core::validate::positive("qty", qty)?;
        let reference = reference.into();
        depot_core::validate::non_empty("reference", &reference)?;
        Ok(Self {
            id: id.into(),
            sku,
            location,
            kind: MovementKind::Pick { reference },
            qty,
            at,
            note: None,
            lot_id: None,
        })
    }

    /// Constructs an adjustment movement. `delta` must be non-zero.
    pub fn adjustment(
        id: impl Into<MovementId>,
        sku: Sku,
        location: LocationCode,
        delta: i64,
        reason: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<Self> {
        if delta == 0 {
            return Err(DomainError::invalid("qty", "adjustment delta must not be zero"));
        }
        let reason = reason.into();
        depot_core::validate::non_empty("reason", &reason)?;
        Ok(Self {
            id: id.into(),
            sku,
            location,
            kind: MovementKind::Adjust { reason },
            qty: delta,
            at,
            note: None,
            lot_id: None,
        })
    }

    /// Constructs the outbound leg of a transfer. `qty` must be > 0.
    pub fn transfer_out(
        id: impl Into<MovementId>,
        sku: Sku,
        from: LocationCode,
        to: LocationCode,
        qty: i64,
        transfer_id: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<Self> {
        depot_core::validate::positive("qty", qty)?;
        let transfer_id = transfer_id.into();
        depot_core::validate::non_empty("transfer_id", &transfer_id)?;
        if from == to {
            return Err(DomainError::invalid(
                "transfer",
                "source and destination locations must differ",
            ));
        }
        Ok(Self {
            id: id.into(),
            sku,
            location: from,
            kind: MovementKind::TransferOut {
                transfer_id,
                to,
            },
            qty,
            at,
            note: None,
            lot_id: None,
        })
    }

    /// Constructs the inbound leg of a transfer. `qty` must be > 0.
    pub fn transfer_in(
        id: impl Into<MovementId>,
        sku: Sku,
        to: LocationCode,
        from: LocationCode,
        qty: i64,
        transfer_id: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<Self> {
        depot_core::validate::positive("qty", qty)?;
        let transfer_id = transfer_id.into();
        depot_core::validate::non_empty("transfer_id", &transfer_id)?;
        if from == to {
            return Err(DomainError::invalid(
                "transfer",
                "source and destination locations must differ",
            ));
        }
        Ok(Self {
            id: id.into(),
            sku,
            location: to,
            kind: MovementKind::TransferIn {
                transfer_id,
                from,
            },
            qty,
            at,
            note: None,
            lot_id: None,
        })
    }

    /// Attaches an optional note.
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        let note = note.into();
        self.note = if note.trim().is_empty() { None } else { Some(note) };
        self
    }

    /// Attaches an optional lot id for lot-tracked movements.
    pub fn with_lot(mut self, lot_id: impl Into<String>) -> Self {
        let lot_id = lot_id.into();
        self.lot_id = if lot_id.trim().is_empty() { None } else { Some(lot_id) };
        self
    }

    /// Movement identifier.
    pub fn id(&self) -> &MovementId {
        &self.id
    }

    /// SKU affected.
    pub fn sku(&self) -> &Sku {
        &self.sku
    }

    /// Location affected.
    pub fn location(&self) -> &LocationCode {
        &self.location
    }

    /// Movement kind.
    pub fn kind(&self) -> &MovementKind {
        &self.kind
    }

    /// Raw quantity. Positive magnitude for most kinds; signed for adjustments.
    pub fn qty(&self) -> i64 {
        self.qty
    }

    /// Signed effect on on-hand inventory at `location`.
    pub fn signed_delta(&self) -> i64 {
        match &self.kind {
            MovementKind::Receipt { .. } => self.qty,
            MovementKind::Pick { .. } => -self.qty,
            MovementKind::Adjust { .. } => self.qty,
            MovementKind::TransferOut { .. } => -self.qty,
            MovementKind::TransferIn { .. } => self.qty,
        }
    }

    /// Timestamp when the movement occurred.
    pub fn at(&self) -> Timestamp {
        self.at
    }

    /// Optional note.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Optional lot/batch identifier.
    pub fn lot_id(&self) -> Option<&str> {
        self.lot_id.as_deref()
    }
}

/// Composite key for per-location SKU balances.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StockKey {
    /// The SKU.
    pub sku: Sku,
    /// The location.
    pub location: LocationCode,
}

impl StockKey {
    /// Creates a new stock key.
    pub fn new(sku: Sku, location: LocationCode) -> Self {
        Self { sku, location }
    }
}

impl fmt::Display for StockKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.sku, self.location)
    }
}

/// Append-only movement ledger with derived running balances.
#[derive(Debug, Clone, Default)]
pub struct StockLedger {
    movements: Vec<Movement>,
    /// Index by movement id for duplicate detection.
    id_index: BTreeMap<String, usize>,
    /// Running on-hand balance per (sku, location).
    balances: BTreeMap<StockKey, i64>,
}

impl StockLedger {
    /// Creates an empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of recorded movements.
    pub fn len(&self) -> usize {
        self.movements.len()
    }

    /// Returns true when the ledger has no movements.
    pub fn is_empty(&self) -> bool {
        self.movements.is_empty()
    }

    /// Returns all movements in append order.
    pub fn movements(&self) -> &[Movement] {
        &self.movements
    }

    /// Looks up a movement by id.
    pub fn get(&self, id: &str) -> Option<&Movement> {
        self.id_index.get(id).and_then(|i| self.movements.get(*i))
    }

    /// Current on-hand balance for a SKU at a location.
    pub fn on_hand(&self, sku: &Sku, location: &LocationCode) -> i64 {
        let key = StockKey::new(sku.clone(), location.clone());
        self.balances.get(&key).copied().unwrap_or(0)
    }

    /// Current on-hand balance for a stock key.
    pub fn on_hand_key(&self, key: &StockKey) -> i64 {
        self.balances.get(key).copied().unwrap_or(0)
    }

    /// Total on-hand across all locations for a SKU.
    pub fn total_on_hand(&self, sku: &Sku) -> i64 {
        self.balances
            .iter()
            .filter(|(k, _)| &k.sku == sku)
            .map(|(_, qty)| *qty)
            .sum()
    }

    /// Returns all stock keys with non-zero balances.
    pub fn non_zero_keys(&self) -> Vec<StockKey> {
        self.balances
            .iter()
            .filter(|(_, q)| **q != 0)
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Returns all balances (including zero) as a snapshot.
    pub fn balances(&self) -> &BTreeMap<StockKey, i64> {
        &self.balances
    }

    /// Appends a movement after validating it.
    ///
    /// Rejects duplicate movement ids and movements that would make the resulting
    /// on-hand balance negative (stock cannot go below zero through picks/transfers
    /// out; adjustments that drive negative are also rejected).
    pub fn append(&mut self, movement: Movement) -> DomainResult<()> {
        if self.id_index.contains_key(movement.id().as_str()) {
            return Err(DomainError::Conflict(format!(
                "duplicate movement id {}",
                movement.id()
            )));
        }

        let key = StockKey::new(movement.sku().clone(), movement.location().clone());
        let current = self.balances.get(&key).copied().unwrap_or(0);
        let next = current + movement.signed_delta();
        if next < 0 {
            return Err(DomainError::InsufficientStock {
                sku: movement.sku().to_string(),
                requested: movement.signed_delta().unsigned_abs() as i64,
                available: current,
            });
        }

        let idx = self.movements.len();
        self.id_index.insert(movement.id().as_str().to_owned(), idx);
        self.balances.insert(key, next);
        self.movements.push(movement);
        Ok(())
    }

    /// Records a receipt.
    pub fn record_receipt(
        &mut self,
        id: impl Into<MovementId>,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<&Movement> {
        let m = Movement::receipt(id, sku, location, qty, reference, at)?;
        let id = m.id().as_str().to_owned();
        self.append(m)?;
        Ok(self.get(&id).expect("just appended"))
    }

    /// Records a pick. Fails if on-hand would go negative.
    pub fn record_pick(
        &mut self,
        id: impl Into<MovementId>,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<&Movement> {
        let m = Movement::pick(id, sku, location, qty, reference, at)?;
        let id = m.id().as_str().to_owned();
        self.append(m)?;
        Ok(self.get(&id).expect("just appended"))
    }

    /// Records an adjustment. Fails if on-hand would go negative.
    pub fn record_adjustment(
        &mut self,
        id: impl Into<MovementId>,
        sku: Sku,
        location: LocationCode,
        delta: i64,
        reason: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<&Movement> {
        let m = Movement::adjustment(id, sku, location, delta, reason, at)?;
        let id = m.id().as_str().to_owned();
        self.append(m)?;
        Ok(self.get(&id).expect("just appended"))
    }

    /// Records a transfer as two atomic ledger entries (out then in).
    ///
    /// If the outbound leg fails (e.g. insufficient stock), nothing is appended.
    pub fn record_transfer(
        &mut self,
        out_id: impl Into<MovementId>,
        in_id: impl Into<MovementId>,
        sku: Sku,
        from: LocationCode,
        to: LocationCode,
        qty: i64,
        transfer_id: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<()> {
        let transfer_id = transfer_id.into();
        let out = Movement::transfer_out(
            out_id,
            sku.clone(),
            from.clone(),
            to.clone(),
            qty,
            transfer_id.clone(),
            at,
        )?;
        let in_mv = Movement::transfer_in(in_id, sku, to, from, qty, transfer_id, at)?;

        // Validate both before mutating: check out delta against current, in against
        // post-out state (in is always positive).
        let out_key = StockKey::new(out.sku().clone(), out.location().clone());
        let out_cur = self.balances.get(&out_key).copied().unwrap_or(0);
        let out_next = out_cur + out.signed_delta();
        if out_next < 0 {
            return Err(DomainError::InsufficientStock {
                sku: out.sku().to_string(),
                requested: qty,
                available: out_cur,
            });
        }
        if self.id_index.contains_key(out.id().as_str()) {
            return Err(DomainError::Conflict(format!(
                "duplicate movement id {}",
                out.id()
            )));
        }
        if self.id_index.contains_key(in_mv.id().as_str()) {
            return Err(DomainError::Conflict(format!(
                "duplicate movement id {}",
                in_mv.id()
            )));
        }

        self.append(out)?;
        self.append(in_mv)?;
        Ok(())
    }

    /// Returns movements for a SKU, newest last (append order).
    pub fn movements_for_sku(&self, sku: &Sku) -> Vec<&Movement> {
        self.movements.iter().filter(|m| m.sku() == sku).collect()
    }

    /// Returns movements for a location.
    pub fn movements_for_location(&self, location: &LocationCode) -> Vec<&Movement> {
        self.movements
            .iter()
            .filter(|m| m.location() == location)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }

    fn loc(s: &str) -> LocationCode {
        LocationCode::parse(s).unwrap()
    }

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn receipt_increases_on_hand() {
        let mut ledger = StockLedger::new();
        ledger
            .record_receipt(MovementId::new("m1"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 10, "PO-1", ts(1))
            .unwrap();
        assert_eq!(ledger.on_hand(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 10);
        assert_eq!(ledger.len(), 1);
    }

    #[test]
    fn pick_decreases_and_rejects_oversell() {
        let mut ledger = StockLedger::new();
        ledger
            .record_receipt(MovementId::new("m1"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 5, "PO-1", ts(1))
            .unwrap();
        let err = ledger
            .record_pick(MovementId::new("m2"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 6, "ORD-1", ts(2))
            .unwrap_err();
        assert!(matches!(err, DomainError::InsufficientStock { .. }));
        ledger
            .record_pick(MovementId::new("m2"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 5, "ORD-1", ts(2))
            .unwrap();
        assert_eq!(ledger.on_hand(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 0);
    }

    #[test]
    fn adjustment_can_be_negative_but_not_below_zero() {
        let mut ledger = StockLedger::new();
        ledger
            .record_receipt(MovementId::new("m1"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 5, "PO-1", ts(1))
            .unwrap();
        let err = ledger
            .record_adjustment(MovementId::new("m2"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), -6, "damage", ts(2))
            .unwrap_err();
        assert!(matches!(err, DomainError::InsufficientStock { .. }));
        ledger
            .record_adjustment(MovementId::new("m2"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), -3, "damage", ts(2))
            .unwrap();
        assert_eq!(ledger.on_hand(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 2);
    }

    #[test]
    fn transfer_moves_between_locations() {
        let mut ledger = StockLedger::new();
        let a = loc("WH-1/A/01/R1/B1");
        let b = loc("WH-1/A/01/R1/B2");
        ledger
            .record_receipt(MovementId::new("m1"), sku("SKU-1"), a.clone(), 10, "PO-1", ts(1))
            .unwrap();
        ledger
            .record_transfer(MovementId::new("t1-out"), MovementId::new("t1-in"), sku("SKU-1"), a.clone(), b.clone(), 4, "TR-1", ts(2))
            .unwrap();
        assert_eq!(ledger.on_hand(&sku("SKU-1"), &a), 6);
        assert_eq!(ledger.on_hand(&sku("SKU-1"), &b), 4);
        assert_eq!(ledger.total_on_hand(&sku("SKU-1")), 10);
    }

    #[test]
    fn duplicate_movement_id_rejected() {
        let mut ledger = StockLedger::new();
        ledger
            .record_receipt(MovementId::new("m1"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 1, "PO-1", ts(1))
            .unwrap();
        let err = ledger
            .record_receipt(MovementId::new("m1"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 1, "PO-2", ts(2))
            .unwrap_err();
        assert!(matches!(err, DomainError::Conflict(_)));
    }
}
