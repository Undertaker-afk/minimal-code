use std::collections::BTreeMap;

use depot_core::{Currency, CustomerId, Money, OrderId, PageRequest, Sku, Timestamp};
use depot_orders::events::{events_from_history, find_transition_event, OrderEvent, OrderEventKind};
use depot_orders::model::{CustomerAddress, Order, OrderLine, TaxCategory};
use depot_orders::search::{OrderSearch, OrderSearchSort};
use depot_orders::state::OrderState;
use depot_orders::totals::TaxTable;

fn addr() -> CustomerAddress {
    CustomerAddress::new("Acme", "1 Main", None, "City", None, "00000", "US").unwrap()
}

fn order_with(id: &str, cust: &str, state: OrderState, created: i64, qty: i64, unit_minor: i64) -> Order {
    let mut o = Order::new(
        OrderId::new(id),
        CustomerId::new(cust),
        Currency::Eur,
        addr(),
        addr(),
        Timestamp::from_millis(created),
    )
    .unwrap();
    o.add_line(
        OrderLine::new(
            "L1",
            Sku::new("SKU-1"),
            "Item",
            qty,
            Money::new(unit_minor, Currency::Eur),
            0,
            TaxCategory::Standard,
        )
        .unwrap(),
    )
    .unwrap();
    if state != OrderState::Draft {
        // walk a valid path to target for common states
        match state {
            OrderState::Placed => {
                o.transition(OrderState::Placed, Timestamp::from_millis(created + 1), "placed").unwrap();
            }
            OrderState::Paid => {
                o.transition(OrderState::Placed, Timestamp::from_millis(created + 1), "placed").unwrap();
                o.transition(OrderState::Paid, Timestamp::from_millis(created + 2), "paid").unwrap();
            }
            OrderState::Cancelled => {
                o.transition(OrderState::Cancelled, Timestamp::from_millis(created + 1), "cancelled")
                    .unwrap();
            }
            _ => {}
        }
    }
    o
}

fn tax_table() -> TaxTable {
    let mut t = BTreeMap::new();
    t.insert(TaxCategory::Standard, 0);
    t
}

#[test]
fn search_filters_and_sorts() {
    let orders = vec![
        order_with("ORD-1", "C1", OrderState::Placed, 100, 1, 1000),
        order_with("ORD-2", "C2", OrderState::Paid, 200, 1, 3000),
        order_with("ORD-3", "C1", OrderState::Cancelled, 150, 1, 2000),
    ];
    let tax = tax_table();

    let res = OrderSearch::new()
        .with_customer("C1")
        .with_sort(OrderSearchSort::CreatedAsc)
        .find_all(&orders, &tax)
        .unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].id, "ORD-1");
    assert_eq!(res[1].id, "ORD-3");

    let paid = OrderSearch::new()
        .with_status(OrderState::Paid)
        .find_all(&orders, &tax)
        .unwrap();
    assert_eq!(paid.len(), 1);
    assert_eq!(paid[0].id, "ORD-2");

    let page = OrderSearch::new()
        .with_sort(OrderSearchSort::TotalDesc)
        .find_page(&orders, &tax, PageRequest::new(1, 2))
        .unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].id, "ORD-2");
}

#[test]
fn search_date_and_total_range() {
    let orders = vec![
        order_with("ORD-1", "C1", OrderState::Draft, 100, 1, 1000),
        order_with("ORD-2", "C1", OrderState::Draft, 200, 1, 2000),
        order_with("ORD-3", "C1", OrderState::Draft, 300, 1, 3000),
    ];
    let tax = tax_table();
    let res = OrderSearch::new()
        .with_date_range(Timestamp::from_millis(150), Timestamp::from_millis(250))
        .find_all(&orders, &tax)
        .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].id, "ORD-2");

    let res = OrderSearch::new()
        .with_min_total(1500)
        .with_max_total(2500)
        .find_all(&orders, &tax)
        .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].id, "ORD-2");
}

#[test]
fn events_from_order_history() {
    let mut o = order_with("ORD-1", "C1", OrderState::Draft, 100, 1, 1000);
    o.transition(OrderState::Placed, Timestamp::from_millis(110), "placed").unwrap();
    o.transition(OrderState::Paid, Timestamp::from_millis(120), "paid").unwrap();
    let evs = events_from_history(&o);
    assert_eq!(evs.len(), 3); // created + 2 transitions
    assert!(matches!(evs[0].kind, OrderEventKind::Created));
    assert!(matches!(evs[1].kind, OrderEventKind::Transition { to: OrderState::Placed, .. }));
    let paid_ev = find_transition_event(&evs, OrderState::Paid).unwrap();
    assert_eq!(paid_ev.reason.as_deref(), Some("paid"));

    let manual = OrderEvent::line_added(&o, "L2", Timestamp::from_millis(130))
        .with_reason("added")
        .with_metadata("k", "v");
    assert_eq!(manual.kind.code(), "order.line_added");
    assert_eq!(manual.metadata.get("k").map(String::as_str), Some("v"));
}