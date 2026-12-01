use depot_core::{FixedClock, OrderId, Sku, Timestamp};
use depot_inventory::location::LocationCode;
use depot_inventory::reservation::{Reservation, ReservationId, ReservationStatus, ReservationStore};

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}
fn sku(s: &str) -> Sku {
    Sku::new(s)
}
fn loc(s: &str) -> LocationCode {
    LocationCode::parse(s).unwrap()
}

fn make_reservation(id: &str, qty: i64, created: i64, expires: i64) -> Reservation {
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
    let r = make_reservation("R1", 5, 1000, 5000);
    let id = r.id().clone();
    store.insert(r).unwrap();
    assert_eq!(store.get(&id).unwrap().status(), ReservationStatus::Pending);

    store.confirm(&id, ts(2000)).unwrap();
    assert_eq!(
        store.get(&id).unwrap().status(),
        ReservationStatus::Confirmed
    );

    // cannot release confirmed? release is only from pending in many designs; check API
    let mut store2 = ReservationStore::new();
    let r2 = make_reservation("R2", 2, 1000, 5000);
    let id2 = r2.id().clone();
    store2.insert(r2).unwrap();
    store2.release(&id2, ts(1500)).unwrap();
    assert_eq!(
        store2.get(&id2).unwrap().status(),
        ReservationStatus::Released
    );
}

#[test]
fn reserve_and_sweep_expired_with_fixed_clock() {
    let mut store = ReservationStore::new();
    store
        .insert(make_reservation("R1", 1, 0, 1000))
        .unwrap();
    store
        .insert(make_reservation("R2", 1, 0, 2000))
        .unwrap();

    let clock = FixedClock::new(ts(1500));
    let expired = store.sweep_expired(&clock);
    assert_eq!(expired, 1);
    assert_eq!(
        store.get(&ReservationId::new("R1")).unwrap().status(),
        ReservationStatus::Expired
    );
    assert_eq!(
        store.get(&ReservationId::new("R2")).unwrap().status(),
        ReservationStatus::Pending
    );

    let clock2 = FixedClock::new(ts(2500));
    let expired2 = store.sweep_expired(&clock2);
    assert_eq!(expired2, 1);
    assert_eq!(
        store.get(&ReservationId::new("R2")).unwrap().status(),
        ReservationStatus::Expired
    );
}

#[test]
fn expired_reservation_not_allocating() {
    let mut store = ReservationStore::new();
    store
        .insert(make_reservation("R1", 5, 0, 1000))
        .unwrap();
    let before = store.allocated_for(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1"));
    assert_eq!(before, 5);

    let clock = FixedClock::new(ts(1500));
    store.sweep_expired(&clock);
    let after = store.allocated_for(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1"));
    assert_eq!(after, 0);
}

#[test]
fn release_frees_allocation() {
    let mut store = ReservationStore::new();
    let r = make_reservation("R1", 7, 0, 5000);
    let id = r.id().clone();
    store.insert(r).unwrap();
    assert_eq!(
        store.allocated_for(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")),
        7
    );
    store.release(&id, ts(10)).unwrap();
    assert_eq!(
        store.allocated_for(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")),
        0
    );
}
