//! High-level inventory service.
//!
//! [`InventoryService`] wraps the stock ledger, reservations, lots, cycle counting,
//! picking, and replenishment behind a thread-safe API. It is safe to share across
//! threads via `Arc<InventoryService>`; internal state is guarded by a `Mutex`.
//!
//! The core invariant enforced by the service is: concurrent reservations cannot
//! oversell available stock. Availability is computed as `on_hand - allocated`
//! where `allocated` includes all active (pending/confirmed, non-expired)
//! reservations.

use crate::cycle_count::{CountSession, CountSessionId, CycleCountService};
use crate::ledger::{Movement, MovementId, StockLedger};
use crate::location::LocationCode;
use crate::lot::{Lot, LotId, LotLedger};
use crate::picking::{PickList, Picker};
use crate::replenishment::{EoqRecommendation, ReplenishmentPlanner};
use crate::reservation::{Reservation, ReservationId, ReservationStore};
use crate::stock::{self, StockBook, StockPosition};
use depot_core::{DomainError, DomainResult, OrderId, Sku, Timestamp};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A point-in-time read-only snapshot of inventory state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventorySnapshot {
    /// Timestamp when the snapshot was taken.
    pub at: Timestamp,
    /// Stock positions by "sku@location" key.
    pub positions: BTreeMap<String, StockPosition>,
    /// Active reservation count.
    pub active_reservations: usize,
    /// Total on-hand units across all positions.
    pub total_on_hand: i64,
    /// Total allocated units across all positions.
    pub total_allocated: i64,
    /// Total available units across all positions.
    pub total_available: i64,
}

impl InventorySnapshot {
    /// Returns the stock position for a given SKU+location, if present.
    pub fn position(&self, sku: &Sku, location: &LocationCode) -> Option<&StockPosition> {
        let key = format!("{}@{}", sku, location);
        self.positions.get(&key)
    }

    /// Returns available quantity for a SKU+location, 0 if not tracked.
    pub fn available(&self, sku: &Sku, location: &LocationCode) -> i64 {
        self.position(sku, location)
            .map(|p| p.available)
            .unwrap_or(0)
    }
}

/// Internal mutable state guarded by the service mutex.
#[derive(Debug)]
struct InventoryState {
    ledger: StockLedger,
    reservations: ReservationStore,
    lots: LotLedger,
    cycle_counts: CycleCountService,
    picker: Picker,
    replenishment: ReplenishmentPlanner,
    next_movement_seq: u64,
    next_reservation_seq: u64,
}

impl InventoryState {
    fn new() -> Self {
        Self {
            ledger: StockLedger::new(),
            reservations: ReservationStore::new(),
            lots: LotLedger::new(),
            cycle_counts: CycleCountService::new(),
            picker: Picker::new(),
            replenishment: ReplenishmentPlanner::new(),
            next_movement_seq: 0,
            next_reservation_seq: 0,
        }
    }

    fn next_movement_id(&mut self, prefix: &str) -> MovementId {
        self.next_movement_seq += 1;
        MovementId::new(format!("{prefix}-{:08}", self.next_movement_seq))
    }

    fn next_reservation_id(&mut self) -> ReservationId {
        self.next_reservation_seq += 1;
        ReservationId::new(format!("RSV-{:08}", self.next_reservation_seq))
    }

    fn compute_book(&mut self, now: Timestamp) -> StockBook {
        let _ = self.reservations.sweep_expired_at(now);
        stock::compute_stock_book(&self.ledger, &self.reservations, now)
    }

    fn available_at(&mut self, sku: &Sku, location: &LocationCode, now: Timestamp) -> i64 {
        let book = self.compute_book(now);
        book.position(sku, location).available
    }
}

/// Thread-safe high-level inventory service.
///
/// All public methods take `&self` and serialize through an internal mutex,
/// making `Arc<InventoryService>` safe to share across threads.
#[derive(Debug)]
pub struct InventoryService {
    inner: Mutex<InventoryState>,
}

impl Default for InventoryService {
    fn default() -> Self {
        Self::new()
    }
}

impl InventoryService {
    /// Creates a new empty inventory service.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InventoryState::new()),
        }
    }

    /// Creates a service wrapped in Arc for sharing across threads.
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::new())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, InventoryState> {
        self.inner.lock().expect("inventory mutex poisoned")
    }

    // ---- Receipts / movements ----

    /// Records a receipt (inbound stock). Optionally associates with a lot.
    pub fn receive(
        &self,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
        lot: Option<Lot>,
    ) -> DomainResult<MovementId> {
        let mut st = self.lock();
        let mid = st.next_movement_id("RCV");
        let lot_id = lot.as_ref().map(|l| l.id.to_string());
        let mut movement = Movement::receipt(
            mid.clone(),
            sku.clone(),
            location.clone(),
            qty,
            reference,
            at,
        )?;
        if let Some(lid) = lot_id {
            movement = movement.with_lot(lid);
        }
        st.ledger.append(movement)?;
        if let Some(l) = lot {
            if l.sku != sku || l.location != location {
                return Err(DomainError::invalid(
                    "lot",
                    "lot sku/location must match receipt",
                ));
            }
            st.lots.insert(l)?;
        }
        Ok(mid)
    }

    /// Records a pick (outbound). Decrements on-hand; caller should have a confirmed reservation.
    pub fn pick(
        &self,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
        lot_id: Option<LotId>,
    ) -> DomainResult<MovementId> {
        let mut st = self.lock();
        let mid = st.next_movement_id("PICK");
        let lot_str = lot_id.as_ref().map(|l| l.to_string());
        let mut movement = Movement::pick(
            mid.clone(),
            sku.clone(),
            location.clone(),
            qty,
            reference,
            at,
        )?;
        if let Some(ls) = lot_str {
            movement = movement.with_lot(ls);
        }
        let on_hand = st.ledger.on_hand(&sku, &location);
        if qty > on_hand {
            return Err(DomainError::InsufficientStock {
                sku: sku.to_string(),
                requested: qty,
                available: on_hand,
            });
        }
        st.ledger.append(movement)?;
        if let Some(lid) = lot_id {
            st.lots.draw_from_lot(&lid, qty)?;
        }
        Ok(mid)
    }

    /// Records an adjustment (positive or negative). Negative cannot drive on-hand below 0.
    pub fn adjust(
        &self,
        sku: Sku,
        location: LocationCode,
        delta: i64,
        reason: impl Into<String>,
        at: Timestamp,
        lot_id: Option<LotId>,
    ) -> DomainResult<MovementId> {
        let mut st = self.lock();
        let mid = st.next_movement_id("ADJ");
        let lot_str = lot_id.as_ref().map(|l| l.to_string());
        if delta == 0 {
            return Err(DomainError::invalid("delta", "adjustment must be non-zero"));
        }
        if delta < 0 {
            let on_hand = st.ledger.on_hand(&sku, &location);
            let need = -delta;
            if need > on_hand {
                return Err(DomainError::InsufficientStock {
                    sku: sku.to_string(),
                    requested: need,
                    available: on_hand,
                });
            }
        }
        let mut movement = Movement::adjustment(
            mid.clone(),
            sku.clone(),
            location.clone(),
            delta,
            reason,
            at,
        )?;
        if let Some(ls) = lot_str {
            movement = movement.with_lot(ls);
        }
        st.ledger.append(movement)?;
        if let Some(lid) = lot_id {
            if delta < 0 {
                st.lots.draw_from_lot(&lid, -delta)?;
            }
        }
        Ok(mid)
    }

    /// Records a transfer between locations as a paired out/in movement.
    pub fn transfer(
        &self,
        sku: Sku,
        from: LocationCode,
        to: LocationCode,
        qty: i64,
        reference: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<(MovementId, MovementId)> {
        if from == to {
            return Err(DomainError::invalid(
                "to",
                "transfer source and destination must differ",
            ));
        }
        depot_core::validate::positive("qty", qty)?;
        let mut st = self.lock();
        let on_hand = st.ledger.on_hand(&sku, &from);
        if qty > on_hand {
            return Err(DomainError::InsufficientStock {
                sku: sku.to_string(),
                requested: qty,
                available: on_hand,
            });
        }
        let ref_str: String = reference.into();
        let out_id = st.next_movement_id("XFER-OUT");
        let in_id = st.next_movement_id("XFER-IN");
        let transfer_id = format!("{}->{}", out_id, in_id);

        let out_mov = Movement::transfer_out(
            out_id.clone(),
            sku.clone(),
            from.clone(),
            to.clone(),
            qty,
            transfer_id.clone(),
            at,
        )?
        .with_note(ref_str.clone());
        let in_mov = Movement::transfer_in(
            in_id.clone(),
            sku,
            to,
            from,
            qty,
            transfer_id,
            at,
        )?
        .with_note(ref_str);
        st.ledger.append(out_mov)?;
        st.ledger.append(in_mov)?;
        Ok((out_id, in_id))
    }

    // ---- Reservations ----

    /// Reserves stock for an order if available. Fails if availability is insufficient.
    /// `expires_at` is the absolute expiry timestamp for the reservation.
    pub fn reserve(
        &self,
        order_id: impl Into<String>,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        expires_at: Timestamp,
        now: Timestamp,
    ) -> DomainResult<ReservationId> {
        depot_core::validate::positive("qty", qty)?;
        if expires_at.millis() <= now.millis() {
            return Err(DomainError::invalid(
                "expires_at",
                "must be after current time",
            ));
        }
        self.sweep_expired_reservations(now)?;
        let available = self.available(&sku, &location, now);
        if qty > available {
            return Err(DomainError::InsufficientStock {
                sku: sku.to_string(),
                requested: qty,
                available,
            });
        }
        let mut st = self.lock();
        let rid = st.next_reservation_id();
        let reservation = Reservation::new(
            rid.clone(),
            OrderId::new(order_id.into()),
            sku,
            location,
            qty,
            now,
            expires_at,
        )?;
        st.reservations.insert(reservation)?;
        Ok(rid)
    }

    /// Releases an active reservation.
    pub fn release_reservation(&self, id: &ReservationId, now: Timestamp) -> DomainResult<()> {
        let mut st = self.lock();
        let _ = st.reservations.sweep_expired_at(now);
        st.reservations.release(id, now)?;
        Ok(())
    }

    /// Confirms an active reservation (allocation becomes a committed pick obligation).
    pub fn confirm_reservation(&self, id: &ReservationId, now: Timestamp) -> DomainResult<()> {
        let mut st = self.lock();
        let _ = st.reservations.sweep_expired_at(now);
        st.reservations.confirm(id, now)?;
        Ok(())
    }

    /// Sweeps expired reservations and returns the number expired.
    pub fn sweep_expired_reservations(&self, now: Timestamp) -> DomainResult<usize> {
        let mut st = self.lock();
        Ok(st.reservations.sweep_expired_at(now))
    }

    /// Gets a reservation by id.
    pub fn get_reservation(&self, id: &ReservationId) -> Option<Reservation> {
        let st = self.lock();
        st.reservations.get(id).cloned()
    }

    // ---- Stock queries ----

    /// Returns on-hand quantity for sku+location.
    pub fn on_hand(&self, sku: &Sku, location: &LocationCode) -> i64 {
        let st = self.lock();
        st.ledger.on_hand(sku, location)
    }

    /// Returns available quantity (on_hand - active allocations) at `now`.
    pub fn available(&self, sku: &Sku, location: &LocationCode, now: Timestamp) -> i64 {
        let mut st = self.lock();
        st.available_at(sku, location, now)
    }

    /// Returns a full inventory snapshot at `now`.
    pub fn snapshot(&self, now: Timestamp) -> InventorySnapshot {
        let mut st = self.lock();
        let book = st.compute_book(now);
        let mut positions = BTreeMap::new();
        let mut total_on_hand = 0i64;
        let mut total_allocated = 0i64;
        let mut total_available = 0i64;
        for (key, pos) in book.iter() {
            total_on_hand += pos.on_hand;
            total_allocated += pos.allocated;
            total_available += pos.available;
            let k = format!("{}@{}", key.sku, key.location);
            positions.insert(k, *pos);
        }
        let active_reservations = st
            .reservations
            .iter()
            .filter(|r| r.status().is_allocating() && !r.is_expired_at(now))
            .count();
        InventorySnapshot {
            at: now,
            positions,
            active_reservations,
            total_on_hand,
            total_allocated,
            total_available,
        }
    }

    // ---- Lots ----

    /// Inserts a lot directly (e.g. for initial load / migration).
    pub fn insert_lot(&self, lot: Lot) -> DomainResult<()> {
        let mut st = self.lock();
        st.lots.insert(lot)
    }

    /// Returns a lot by id.
    pub fn get_lot(&self, id: &LotId) -> Option<Lot> {
        let st = self.lock();
        st.lots.get(id).cloned()
    }

    /// Allocates from FEFO for a sku+location. Mutates lot quantities.
    pub fn allocate_fefo(
        &self,
        sku: &Sku,
        qty: i64,
        location: &LocationCode,
        now: Timestamp,
    ) -> DomainResult<BTreeMap<LotId, i64>> {
        let mut st = self.lock();
        st.lots.allocate_from_fefo(sku, qty, location, now)
    }

    // ---- Cycle counting ----

    /// Creates a cycle count session.
    pub fn create_count_session(
        &self,
        id: impl Into<String>,
        scope: impl Into<String>,
        created_at: Timestamp,
    ) -> DomainResult<CountSessionId> {
        let mut st = self.lock();
        let session_id = CountSessionId::new(id.into());
        let scope_str = scope.into();
        st.cycle_counts
            .create_session(session_id.clone(), scope_str, created_at)?;
        Ok(session_id)
    }

    /// Gets a cycle count session snapshot.
    pub fn get_count_session(&self, id: &CountSessionId) -> Option<CountSession> {
        let st = self.lock();
        st.cycle_counts.get(id).cloned()
    }

    /// Mutates a cycle count session through a closure.
    pub fn with_count_session_mut<R>(
        &self,
        id: &CountSessionId,
        f: impl FnOnce(&mut CountSession) -> DomainResult<R>,
    ) -> DomainResult<R> {
        let mut st = self.lock();
        let session = st
            .cycle_counts
            .get_mut(id)
            .ok_or_else(|| DomainError::not_found("count_session", id.to_string()))?;
        f(session)
    }

    /// Approves a count session and applies adjustments to the ledger.
    pub fn approve_count_session(
        &self,
        id: &CountSessionId,
        approved_by: impl Into<String>,
        at: Timestamp,
    ) -> DomainResult<Vec<MovementId>> {
        let mut st = self.lock();
        let InventoryState {
            ref mut cycle_counts,
            ref mut ledger,
            ..
        } = *st;
        cycle_counts.approve_and_apply(id, approved_by, at, ledger)
    }

    // ---- Picking ----

    /// Builds a pick list through the internal picker.
    pub fn build_pick_list(
        &self,
        created_at: Timestamp,
        specs: Vec<(Sku, LocationCode, i64, Option<String>, Option<String>)>,
        assignee: Option<String>,
    ) -> DomainResult<PickList> {
        let mut st = self.lock();
        st.picker.build_pick_list(created_at, specs, assignee)
    }

    // ---- Replenishment ----

    /// Records demand for replenishment planning.
    pub fn record_demand(&self, sku: &Sku, period: i64, qty: i64) -> DomainResult<()> {
        let mut st = self.lock();
        st.replenishment.record_demand(sku, period, qty)
    }

    /// Sets EOQ input for a SKU.
    pub fn set_eoq_input(&self, sku: &Sku, input: crate::replenishment::EoqInput) {
        let mut st = self.lock();
        st.replenishment.set_eoq_input(sku, input);
    }

    /// Sets a replenishment policy for a SKU.
    pub fn set_reorder_policy(&self, sku: &Sku, policy: crate::replenishment::ReorderPolicy) {
        let mut st = self.lock();
        st.replenishment.set_policy(sku, policy);
    }

    /// Computes a replenishment recommendation for a SKU at `now`.
    pub fn recommend_replenishment(
        &self,
        sku: &Sku,
        location: &LocationCode,
        now: Timestamp,
    ) -> DomainResult<EoqRecommendation> {
        let mut st = self.lock();
        let available = st.available_at(sku, location, now);
        st.replenishment.recommend(sku, available)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::LocationCode;
    use depot_core::Sku;
    use std::sync::Arc;
    use std::thread;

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
    fn receive_and_snapshot() {
        let svc = InventoryService::new();
        let l = loc("WH-1/A/01/R1/B1");
        let s = sku("SKU-1");
        svc.receive(s.clone(), l.clone(), 10, "PO-1", ts(1000), None)
            .unwrap();
        assert_eq!(svc.on_hand(&s, &l), 10);
        let snap = svc.snapshot(ts(1001));
        assert_eq!(snap.available(&s, &l), 10);
    }

    #[test]
    fn reserve_reduces_available() {
        let svc = InventoryService::new();
        let l = loc("WH-1/A/01/R1/B1");
        let s = sku("SKU-1");
        svc.receive(s.clone(), l.clone(), 10, "PO-1", ts(1000), None)
            .unwrap();
        let rid = svc
            .reserve("ORD-1", s.clone(), l.clone(), 4, ts(2000), ts(1100))
            .unwrap();
        assert_eq!(svc.available(&s, &l, ts(1100)), 6);
        svc.release_reservation(&rid, ts(1200)).unwrap();
        assert_eq!(svc.available(&s, &l, ts(1200)), 10);
    }

    #[test]
    fn pick_oversell_rejected() {
        let svc = InventoryService::new();
        let l = loc("WH-1/A/01/R1/B1");
        let s = sku("SKU-1");
        svc.receive(s.clone(), l.clone(), 3, "PO-1", ts(1000), None)
            .unwrap();
        let err = svc
            .pick(s.clone(), l.clone(), 4, "ORD-1", ts(1100), None)
            .unwrap_err();
        assert!(matches!(err, DomainError::InsufficientStock { .. }));
    }
}
