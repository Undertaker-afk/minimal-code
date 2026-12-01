//! Stock reservations with expiry, release, confirm, and sweep.
//!
//! Reservations allocate available stock for an order at a specific SKU/location.
//! They are time-bound: expired pending reservations can be swept by passing the
//! current [`Timestamp`] (from a [`Clock`] in the service layer).

use crate::ledger::StockKey;
use crate::location::LocationCode;
use depot_core::{Clock, DomainError, DomainResult, OrderId, Sku, Timestamp};
use std::collections::BTreeMap;
use std::fmt;

/// Unique reservation identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReservationId(String);

impl ReservationId {
    /// Creates a reservation id.
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// Returns the raw id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ReservationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Reservation lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationStatus {
    /// Active hold against available stock.
    Pending,
    /// Confirmed by downstream fulfillment/pick; still allocated until consumed by pick.
    Confirmed,
    /// Released back to available stock.
    Released,
    /// Expired by sweep.
    Expired,
}

impl ReservationStatus {
    /// Whether the reservation currently allocates stock.
    pub fn is_allocating(self) -> bool {
        matches!(self, Self::Pending | Self::Confirmed)
    }

    /// Terminal status label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Confirmed => "confirmed",
            Self::Released => "released",
            Self::Expired => "expired",
        }
    }
}

impl fmt::Display for ReservationStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A stock reservation for an order line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    id: ReservationId,
    order_id: OrderId,
    sku: Sku,
    location: LocationCode,
    qty: i64,
    status: ReservationStatus,
    created_at: Timestamp,
    expires_at: Timestamp,
    updated_at: Timestamp,
}

impl Reservation {
    /// Creates a pending reservation. `qty` must be > 0 and expiry must be after creation.
    pub fn new(
        id: impl Into<ReservationId>,
        order_id: OrderId,
        sku: Sku,
        location: LocationCode,
        qty: i64,
        created_at: Timestamp,
        expires_at: Timestamp,
    ) -> DomainResult<Self> {
        let id = id.into();
        depot_core::validate::non_empty("reservation_id", id.as_str())?;
        depot_core::validate::non_empty("order_id", order_id.as_str())?;
        depot_core::validate::positive("qty", qty)?;
        if expires_at.millis() <= created_at.millis() {
            return Err(DomainError::invalid(
                "expires_at",
                "expiry must be after created_at",
            ));
        }
        Ok(Self {
            id,
            order_id,
            sku,
            location,
            qty,
            status: ReservationStatus::Pending,
            created_at,
            expires_at,
            updated_at: created_at,
        })
    }

    /// Reservation id.
    pub fn id(&self) -> &ReservationId {
        &self.id
    }
    /// Order id.
    pub fn order_id(&self) -> &OrderId {
        &self.order_id
    }
    /// SKU.
    pub fn sku(&self) -> &Sku {
        &self.sku
    }
    /// Location.
    pub fn location(&self) -> &LocationCode {
        &self.location
    }
    /// Reserved quantity.
    pub fn qty(&self) -> i64 {
        self.qty
    }
    /// Current status.
    pub fn status(&self) -> ReservationStatus {
        self.status
    }
    /// Creation timestamp.
    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }
    /// Expiry timestamp.
    pub fn expires_at(&self) -> Timestamp {
        self.expires_at
    }
    /// Last update timestamp.
    pub fn updated_at(&self) -> Timestamp {
        self.updated_at
    }

    /// Stock key for this reservation.
    pub fn stock_key(&self) -> StockKey {
        StockKey::new(self.sku.clone(), self.location.clone())
    }

    /// Whether the reservation has expired at `now`.
    pub fn is_expired_at(&self, now: Timestamp) -> bool {
        self.status == ReservationStatus::Pending && now.millis() >= self.expires_at.millis()
    }

    /// Releases a pending or confirmed reservation.
    pub fn release(&mut self, at: Timestamp) -> DomainResult<()> {
        match self.status {
            ReservationStatus::Pending | ReservationStatus::Confirmed => {
                self.status = ReservationStatus::Released;
                self.updated_at = at;
                Ok(())
            }
            ReservationStatus::Released => Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "released".to_owned(),
            }),
            ReservationStatus::Expired => Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "released".to_owned(),
            }),
        }
    }

    /// Confirms a pending reservation.
    pub fn confirm(&mut self, at: Timestamp) -> DomainResult<()> {
        match self.status {
            ReservationStatus::Pending => {
                if at.millis() >= self.expires_at.millis() {
                    return Err(DomainError::InvalidTransition {
                        from: "pending(expired)".to_owned(),
                        to: "confirmed".to_owned(),
                    });
                }
                self.status = ReservationStatus::Confirmed;
                self.updated_at = at;
                Ok(())
            }
            ReservationStatus::Confirmed => Ok(()), // idempotent
            other => Err(DomainError::InvalidTransition {
                from: other.to_string(),
                to: "confirmed".to_owned(),
            }),
        }
    }

    /// Marks pending reservation expired. Only valid for pending reservations whose
    /// expiry has passed.
    pub fn expire(&mut self, at: Timestamp) -> DomainResult<()> {
        match self.status {
            ReservationStatus::Pending => {
                if at.millis() < self.expires_at.millis() {
                    return Err(DomainError::invalid(
                        "expires_at",
                        "reservation has not reached expiry",
                    ));
                }
                self.status = ReservationStatus::Expired;
                self.updated_at = at;
                Ok(())
            }
            ReservationStatus::Expired => Ok(()),
            other => Err(DomainError::InvalidTransition {
                from: other.to_string(),
                to: "expired".to_owned(),
            }),
        }
    }
}

/// In-memory reservation store.
#[derive(Debug, Clone, Default)]
pub struct ReservationStore {
    reservations: BTreeMap<String, Reservation>,
}

impl ReservationStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of reservations.
    pub fn len(&self) -> usize {
        self.reservations.len()
    }

    /// Whether store is empty.
    pub fn is_empty(&self) -> bool {
        self.reservations.is_empty()
    }

    /// Gets a reservation by id.
    pub fn get(&self, id: &ReservationId) -> Option<&Reservation> {
        self.reservations.get(id.as_str())
    }

    /// Gets a mutable reservation by id.
    pub fn get_mut(&mut self, id: &ReservationId) -> Option<&mut Reservation> {
        self.reservations.get_mut(id.as_str())
    }

    /// Iterates all reservations.
    pub fn iter(&self) -> impl Iterator<Item = &Reservation> {
        self.reservations.values()
    }

    /// Inserts a new reservation. Rejects duplicate ids.
    pub fn insert(&mut self, reservation: Reservation) -> DomainResult<()> {
        let id = reservation.id().as_str().to_owned();
        if self.reservations.contains_key(&id) {
            return Err(DomainError::Conflict(format!(
                "duplicate reservation id {id}"
            )));
        }
        self.reservations.insert(id, reservation);
        Ok(())
    }

    /// Allocated quantity for a stock key (pending + confirmed only).
    pub fn allocated_for_key(&self, key: &StockKey) -> i64 {
        self.reservations
            .values()
            .filter(|r| r.status().is_allocating() && &r.stock_key() == key)
            .map(|r| r.qty())
            .sum()
    }

    /// Allocated quantity for SKU at location.
    pub fn allocated_for(&self, sku: &Sku, location: &LocationCode) -> i64 {
        let key = StockKey::new(sku.clone(), location.clone());
        self.allocated_for_key(&key)
    }

    /// Total allocated units per stock key.
    pub fn allocated_by_key(&self) -> BTreeMap<StockKey, i64> {
        let mut out = BTreeMap::new();
        for r in self.reservations.values() {
            if r.status().is_allocating() {
                *out.entry(r.stock_key()).or_insert(0) += r.qty();
            }
        }
        out
    }

    /// Releases a reservation by id.
    pub fn release(&mut self, id: &ReservationId, at: Timestamp) -> DomainResult<&Reservation> {
        let r = self
            .reservations
            .get_mut(id.as_str())
            .ok_or_else(|| DomainError::not_found("reservation", id.as_str()))?;
        r.release(at)?;
        Ok(self.reservations.get(id.as_str()).unwrap())
    }

    /// Confirms a reservation by id.
    pub fn confirm(&mut self, id: &ReservationId, at: Timestamp) -> DomainResult<&Reservation> {
        let r = self
            .reservations
            .get_mut(id.as_str())
            .ok_or_else(|| DomainError::not_found("reservation", id.as_str()))?;
        r.confirm(at)?;
        Ok(self.reservations.get(id.as_str()).unwrap())
    }

    /// Sweeps expired pending reservations using a clock.
    pub fn sweep_expired(&mut self, clock: &dyn Clock) -> usize {
        let now = clock.now();
        self.sweep_expired_at(now)
    }

    /// Sweeps expired pending reservations at a specific timestamp.
    pub fn sweep_expired_at(&mut self, now: Timestamp) -> usize {
        let mut count = 0usize;
        for r in self.reservations.values_mut() {
            if r.is_expired_at(now) && r.expire(now).is_ok() {
                count += 1;
            }
        }
        count
    }

    /// Reservations for an order.
    pub fn for_order(&self, order_id: &OrderId) -> Vec<&Reservation> {
        self.reservations
            .values()
            .filter(|r| r.order_id() == order_id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::FixedClock;

    fn loc(s: &str) -> LocationCode {
        LocationCode::parse(s).unwrap()
    }
    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }
    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    fn pending(id: &str, qty: i64, created: i64, expires: i64) -> Reservation {
        Reservation::new(
            ReservationId::new(id),
            OrderId::new("ORD-1"),
            sku("SKU-1"),
            loc("WH-1/A/01/R1/B1"),
            qty,
            ts(created),
            ts(expires),
        )
        .unwrap()
    }

    #[test]
    fn reserve_release_confirm_lifecycle() {
        let mut store = ReservationStore::new();
        store.insert(pending("r1", 2, 1000, 2000)).unwrap();
        assert_eq!(store.allocated_for(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 2);
        store.confirm(&ReservationId::new("r1"), ts(1500)).unwrap();
        assert_eq!(
            store.get(&ReservationId::new("r1")).unwrap().status(),
            ReservationStatus::Confirmed
        );
        store.release(&ReservationId::new("r1"), ts(1600)).unwrap();
        assert_eq!(store.allocated_for(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 0);
    }

    #[test]
    fn sweep_expires_pending() {
        let mut store = ReservationStore::new();
        store.insert(pending("r1", 1, 1000, 2000)).unwrap();
        store.insert(pending("r2", 1, 1000, 5000)).unwrap();
        let clock = FixedClock::new(Timestamp::from_millis(3000));
        let swept = store.sweep_expired(&clock);
        assert_eq!(swept, 1);
        assert_eq!(
            store.get(&ReservationId::new("r1")).unwrap().status(),
            ReservationStatus::Expired
        );
        assert_eq!(
            store.get(&ReservationId::new("r2")).unwrap().status(),
            ReservationStatus::Pending
        );
    }

    #[test]
    fn cannot_confirm_expired_by_time() {
        let mut store = ReservationStore::new();
        store.insert(pending("r1", 1, 1000, 2000)).unwrap();
        let err = store
            .confirm(&ReservationId::new("r1"), ts(2000))
            .unwrap_err();
        assert!(matches!(err, DomainError::InvalidTransition { .. }));
    }
}
