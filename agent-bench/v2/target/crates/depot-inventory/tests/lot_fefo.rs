use depot_core::{Sku, Timestamp};
use depot_inventory::location::LocationCode;
use depot_inventory::lot::{Lot, LotId, LotLedger};

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}
fn sku(s: &str) -> Sku {
    Sku::new(s)
}
fn loc(s: &str) -> LocationCode {
    LocationCode::parse(s).unwrap()
}

fn make_lot(id: &str, expires: i64, qty: i64) -> Lot {
    Lot::new(
        LotId::new(id),
        sku("SKU-1"),
        qty,
        ts(0),
        ts(expires),
        loc("WH-1/A/01/R1/B1"),
    )
    .unwrap()
}

#[test]
fn fefo_orders_by_expiry() {
    let mut ledger = LotLedger::new();
    ledger.insert(make_lot("LOT-A", 5000, 10)).unwrap();
    ledger.insert(make_lot("LOT-B", 2000, 20)).unwrap();
    let order: Vec<LotId> = ledger
        .fefo_order_for_sku(&sku("SKU-1"), ts(0))
        .iter()
        .map(|l| l.id.clone())
        .collect();
    assert_eq!(order[0], LotId::new("LOT-B"));
    assert_eq!(order[1], LotId::new("LOT-A"));
}

#[test]
fn fefo_allocation_draws_in_expiry_order() {
    let mut ledger = LotLedger::new();
    ledger.insert(make_lot("LOT-A", 5000, 10)).unwrap();
    ledger.insert(make_lot("LOT-B", 2000, 20)).unwrap();

    let alloc = ledger
        .allocate_from_fefo(&sku("SKU-1"), 25, &loc("WH-1/A/01/R1/B1"), ts(0))
        .unwrap();
    assert_eq!(alloc.get(&LotId::new("LOT-B")).copied(), Some(20));
    assert_eq!(alloc.get(&LotId::new("LOT-A")).copied(), Some(5));
}

#[test]
fn fefo_allocation_rejects_insufficient() {
    let mut ledger = LotLedger::new();
    ledger.insert(make_lot("LOT-A", 5000, 10)).unwrap();
    let err = ledger
        .allocate_from_fefo(&sku("SKU-1"), 20, &loc("WH-1/A/01/R1/B1"), ts(0))
        .unwrap_err();
    let msg = format!("{:?}", err);
    assert!(msg.contains("InsufficientStock") || msg.contains("Insufficient"));
}

#[test]
fn lot_rejects_bad_dates() {
    let err = Lot::new(
        LotId::new("LOT-X"),
        sku("SKU-1"),
        5,
        ts(1000),
        ts(500), // expires before manufactured
        loc("WH-1/A/01/R1/B1"),
    )
    .unwrap_err();
    let msg = format!("{:?}", err);
    assert!(!msg.is_empty());
}
