use depot_core::{OrderId, Sku, Timestamp};
use depot_inventory::ledger::StockLedger;
use depot_inventory::location::LocationCode;
use depot_inventory::reservation::ReservationStore;
use depot_inventory::stock;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}
fn sku(s: &str) -> Sku {
    Sku::new(s)
}
fn loc(s: &str) -> LocationCode {
    LocationCode::parse(s).unwrap()
}

#[test]
fn ledger_balances_receipt_increases_on_hand() {
    let mut ledger = StockLedger::new();
    let s = sku("SKU-1");
    let l = loc("WH-1/A/01/R1/B1");
    ledger
        .record_receipt(
            depot_inventory::ledger::MovementId::new("r1"),
            s.clone(),
            l.clone(),
            10,
            "PO-1",
            ts(0),
        )
        .unwrap();
    assert_eq!(ledger.on_hand(&s, &l), 10);
}

#[test]
fn ledger_balances_pick_decreases_on_hand() {
    let mut ledger = StockLedger::new();
    let s = sku("SKU-1");
    let l = loc("WH-1/A/01/R1/B1");
    ledger
        .record_receipt(
            depot_inventory::ledger::MovementId::new("r1"),
            s.clone(),
            l.clone(),
            20,
            "PO-1",
            ts(0),
        )
        .unwrap();
    ledger
        .record_pick(
            depot_inventory::ledger::MovementId::new("p1"),
            s.clone(),
            l.clone(),
            5,
            "ORD-1",
            ts(10),
        )
        .unwrap();
    assert_eq!(ledger.on_hand(&s, &l), 15);
}

#[test]
fn ledger_balances_adjustment_changes_on_hand() {
    let mut ledger = StockLedger::new();
    let s = sku("SKU-1");
    let l = loc("WH-1/A/01/R1/B1");
    ledger
        .record_receipt(
            depot_inventory::ledger::MovementId::new("r1"),
            s.clone(),
            l.clone(),
            10,
            "PO-1",
            ts(0),
        )
        .unwrap();
    ledger
        .record_adjustment(
            depot_inventory::ledger::MovementId::new("a1"),
            s.clone(),
            l.clone(),
            -3,
            "damage",
            ts(20),
        )
        .unwrap();
    assert_eq!(ledger.on_hand(&s, &l), 7);
}

#[test]
fn ledger_balances_total_on_hand_across_skus() {
    let mut ledger = StockLedger::new();
    let s1 = sku("SKU-1");
    let s2 = sku("SKU-2");
    let l = loc("WH-1/A/01/R1/B1");
    ledger
        .record_receipt(
            depot_inventory::ledger::MovementId::new("r1"),
            s1.clone(),
            l.clone(),
            10,
            "PO-1",
            ts(0),
        )
        .unwrap();
    ledger
        .record_receipt(
            depot_inventory::ledger::MovementId::new("r2"),
            s2.clone(),
            l.clone(),
            20,
            "PO-2",
            ts(0),
        )
        .unwrap();
    assert_eq!(ledger.total_on_hand(&s1) + ledger.total_on_hand(&s2), 30);
}

#[test]
fn stock_book_reflects_reservations() {
    let mut ledger = StockLedger::new();
    let mut reservations = ReservationStore::new();
    let s = sku("SKU-1");
    let l = loc("WH-1/A/01/R1/B1");

    ledger
        .record_receipt(
            depot_inventory::ledger::MovementId::new("r1"),
            s.clone(),
            l.clone(),
            100,
            "PO-1",
            ts(0),
        )
        .unwrap();

    let book = stock::compute_stock_book(&ledger, &reservations, ts(0));
    assert_eq!(book.position(&s, &l).available, 100);

    let r = depot_inventory::reservation::Reservation::new(
        depot_inventory::reservation::ReservationId::new("RSV-1"),
        OrderId::new("ORD-1"),
        s.clone(),
        l.clone(),
        30,
        ts(0),
        ts(9999),
    )
    .unwrap();
    reservations.insert(r).unwrap();
    let book = stock::compute_stock_book(&ledger, &reservations, ts(1));
    assert_eq!(book.position(&s, &l).on_hand, 100);
    assert_eq!(book.position(&s, &l).allocated, 30);
    assert_eq!(book.position(&s, &l).available, 70);
}
