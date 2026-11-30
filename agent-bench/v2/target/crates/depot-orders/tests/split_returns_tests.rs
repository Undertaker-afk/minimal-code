use std::collections::BTreeMap;

use depot_core::{Currency, CustomerId, Money, OrderId, Sku, Timestamp, WarehouseId};
use depot_orders::model::{CustomerAddress, Order, OrderLine, TaxCategory};
use depot_orders::returns::{
    can_transition_return, compute_refund, return_from_order, ReturnReason, ReturnRequest, ReturnStatus,
};
use depot_orders::split::{availability_from_triples, split_order, total_available};

fn addr() -> CustomerAddress {
    CustomerAddress::new("Acme", "1 Main", None, "City", None, "00000", "US").unwrap()
}

fn make_order() -> Order {
    let mut order = Order::new(
        OrderId::new("ORD-1"),
        CustomerId::new("CUST-1"),
        Currency::Eur,
        addr(),
        addr(),
        Timestamp::from_millis(0),
    )
    .unwrap();
    order
        .add_line(
            OrderLine::new(
                "L1",
                Sku::new("SKU-1"),
                "A",
                5,
                Money::new(1000, Currency::Eur),
                0,
                TaxCategory::Standard,
            )
            .unwrap(),
        )
        .unwrap();
    order
        .add_line(
            OrderLine::new(
                "L2",
                Sku::new("SKU-2"),
                "B",
                2,
                Money::new(500, Currency::Eur),
                0,
                TaxCategory::Standard,
            )
            .unwrap(),
        )
        .unwrap();
    order
}

#[test]
fn split_fully_allocated() {
    let order = make_order();
    let avail = availability_from_triples(&[
        (Sku::new("SKU-1"), WarehouseId::new("WH-A"), 3),
        (Sku::new("SKU-1"), WarehouseId::new("WH-B"), 2),
        (Sku::new("SKU-2"), WarehouseId::new("WH-B"), 5),
    ]);
    let res = split_order(&order, &avail).unwrap();
    assert!(res.is_fully_allocated());
    assert_eq!(res.allocated_quantity(), 7);
    assert_eq!(res.warehouse_count(), 2);
}

#[test]
fn split_partial_unallocated() {
    let order = make_order();
    let avail = availability_from_triples(&[
        (Sku::new("SKU-1"), WarehouseId::new("WH-A"), 2),
        (Sku::new("SKU-2"), WarehouseId::new("WH-A"), 1),
    ]);
    let res = split_order(&order, &avail).unwrap();
    assert!(!res.is_fully_allocated());
    assert_eq!(res.unallocated_quantity(), 4); // 3 of SKU-1, 1 of SKU-2
    assert_eq!(res.allocated_quantity(), 3);
    assert_eq!(total_available(&avail, &Sku::new("SKU-1")), 2);
}

#[test]
fn split_prefers_preferred_warehouse() {
    let mut order = make_order();
    // set preferred on L1 to WH-B
    order.line_mut("L1").unwrap().preferred_warehouse = Some(WarehouseId::new("WH-B"));
    let avail = availability_from_triples(&[
        (Sku::new("SKU-1"), WarehouseId::new("WH-A"), 5),
        (Sku::new("SKU-1"), WarehouseId::new("WH-B"), 5),
        (Sku::new("SKU-2"), WarehouseId::new("WH-A"), 2),
    ]);
    let res = split_order(&order, &avail).unwrap();
    assert!(res.is_fully_allocated());
    let whb = res.shipments.iter().find(|s| s.warehouse_id.as_str() == "WH-B").unwrap();
    let l1_alloc: i64 = whb
        .allocations
        .iter()
        .filter(|a| a.line_id == "L1")
        .map(|a| a.quantity)
        .sum();
    assert_eq!(l1_alloc, 5);
}

#[test]
fn return_request_refund_computation() {
    let order = make_order();
    let req = return_from_order(
        "RMA-1",
        &order,
        ReturnReason::CustomerRemorse,
        &[("L1".to_string(), 2)],
        Timestamp::from_millis(100),
    )
    .unwrap();
    assert_eq!(req.status, ReturnStatus::Requested);
    assert_eq!(req.restocking_fee_bps, 1500); // remorse default
    let calc = compute_refund(&req).unwrap();
    // gross = 2000, net = 2000 (no line disc), restocking 15% = 300, refundable 1700
    assert_eq!(calc.gross, Money::new(2000, Currency::Eur));
    assert_eq!(calc.restocking_fee, Money::new(300, Currency::Eur));
    assert_eq!(calc.refundable, Money::new(1700, Currency::Eur));
}

#[test]
fn return_status_transitions() {
    assert!(can_transition_return(ReturnStatus::Requested, ReturnStatus::Approved));
    assert!(can_transition_return(ReturnStatus::Approved, ReturnStatus::Received));
    assert!(can_transition_return(ReturnStatus::Received, ReturnStatus::Refunded));
    assert!(!can_transition_return(ReturnStatus::Rejected, ReturnStatus::Approved));
    assert!(!can_transition_return(ReturnStatus::Closed, ReturnStatus::Refunded));
}