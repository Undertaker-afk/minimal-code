use depot_core::{Currency, DomainError, Money, OrderId, Sku, Timestamp, CustomerId};
use depot_orders::model::{CustomerAddress, Order, OrderLine, TaxCategory};
use depot_orders::returns::{compute_refund, return_from_order, ReturnReason};
use depot_orders::state::{can_transition, OrderState, OrderStateMachine};

fn addr() -> CustomerAddress {
    CustomerAddress::new("Acme", "1 Main", None, "City", None, "00000", "US").unwrap()
}

fn make_order() -> Order {
    let mut order = Order::new(
        OrderId::new("ORD-H03"),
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
                "Discounted widget",
                4,
                Money::new(2500, Currency::Eur),
                2000, // 20% line discount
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
                "Full price widget",
                2,
                Money::new(1000, Currency::Eur),
                0,
                TaxCategory::Standard,
            )
            .unwrap(),
        )
        .unwrap();
    order
}

// --- State machine: invalid transitions must be rejected ---

#[test]
fn shipped_cannot_transition_to_paid() {
    assert!(
        !can_transition(OrderState::Shipped, OrderState::Paid),
        "shipped orders must not transition back to paid"
    );
    let err = OrderStateMachine::with_state(OrderState::Shipped)
        .transition(OrderState::Paid, Timestamp::from_millis(1), "regression")
        .unwrap_err();
    assert!(matches!(err, DomainError::InvalidTransition { .. }));
}

#[test]
fn cancelled_cannot_transition_to_placed() {
    assert!(
        !can_transition(OrderState::Cancelled, OrderState::Placed),
        "cancelled orders must not be re-placed"
    );
    let err = OrderStateMachine::with_state(OrderState::Cancelled)
        .transition(OrderState::Placed, Timestamp::from_millis(1), "regression")
        .unwrap_err();
    assert!(matches!(err, DomainError::InvalidTransition { .. }));
}

// --- Returns: refund respects line discount and restocking fee ---

#[test]
fn partial_return_refund_respects_line_discount_and_restocking() {
    let order = make_order();
    // Return 2 of 4 discounted units (L1: 25.00 EUR each, 20% line discount).
    // Seller-fault reason => 0% restocking.
    let req = return_from_order(
        "RMA-H03-1",
        &order,
        ReturnReason::Damaged,
        &[("L1".to_string(), 2)],
        Timestamp::from_millis(100),
    )
    .unwrap();
    let calc = compute_refund(&req).unwrap();

    // gross = 2 * 2500 = 5000
    // line discount = 5000 * 20% = 1000
    // merchandise net = 4000
    // restocking 0% (seller fault) = 0
    // refundable = 4000
    assert_eq!(calc.gross, Money::new(5000, Currency::Eur));
    assert_eq!(calc.line_discount_total, Money::new(1000, Currency::Eur));
    assert_eq!(calc.merchandise_net, Money::new(4000, Currency::Eur));
    assert_eq!(calc.restocking_fee, Money::new(0, Currency::Eur));
    assert_eq!(calc.refundable, Money::new(4000, Currency::Eur));
}

#[test]
fn partial_return_refund_respects_line_discount_with_restocking() {
    let order = make_order();
    // Return 1 of 4 discounted units (L1: 25.00 EUR, 20% discount), remorse => 15% restocking.
    let req = return_from_order(
        "RMA-H03-2",
        &order,
        ReturnReason::CustomerRemorse,
        &[("L1".to_string(), 1)],
        Timestamp::from_millis(100),
    )
    .unwrap();
    let calc = compute_refund(&req).unwrap();

    // gross = 2500
    // line discount = 500
    // merchandise net = 2000
    // restocking 15% of 2000 = 300
    // refundable = 1700
    assert_eq!(calc.gross, Money::new(2500, Currency::Eur));
    assert_eq!(calc.line_discount_total, Money::new(500, Currency::Eur));
    assert_eq!(calc.merchandise_net, Money::new(2000, Currency::Eur));
    assert_eq!(calc.restocking_fee, Money::new(300, Currency::Eur));
    assert_eq!(calc.refundable, Money::new(1700, Currency::Eur));
}
