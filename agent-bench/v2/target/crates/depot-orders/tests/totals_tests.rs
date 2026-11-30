use std::collections::BTreeMap;

use depot_core::{Currency, CustomerId, Money, OrderId, Sku, Timestamp};
use depot_orders::model::{CustomerAddress, Order, OrderLine, TaxCategory};
use depot_orders::totals::{compute_totals, tax_bps, validate_tax_table, TaxTable};

fn addr() -> CustomerAddress {
    CustomerAddress::new("Acme", "1 Main", None, "City", None, "00000", "US").unwrap()
}

fn base_order() -> Order {
    Order::new(
        OrderId::new("ORD-1"),
        CustomerId::new("CUST-1"),
        Currency::Eur,
        addr(),
        addr(),
        Timestamp::from_millis(0),
    )
    .unwrap()
}

#[test]
fn totals_single_line_no_discounts() {
    let mut order = base_order();
    order
        .add_line(
            OrderLine::new(
                "L1",
                Sku::new("SKU-1"),
                "Widget",
                2,
                Money::new(1000, Currency::Eur),
                0,
                TaxCategory::Standard,
            )
            .unwrap(),
        )
        .unwrap();
    let mut tax: TaxTable = BTreeMap::new();
    tax.insert(TaxCategory::Standard, 2000); // 20%
    let t = compute_totals(&order, &tax).unwrap();
    assert_eq!(t.gross_subtotal, Money::new(2000, Currency::Eur));
    assert_eq!(t.line_discount_total, Money::new(0, Currency::Eur));
    assert_eq!(t.order_discount_total, Money::new(0, Currency::Eur));
    assert_eq!(t.taxable_amount, Money::new(2000, Currency::Eur));
    assert_eq!(t.tax_total, Money::new(400, Currency::Eur));
    assert_eq!(t.grand_total, Money::new(2400, Currency::Eur));
    assert_eq!(t.lines.len(), 1);
    assert_eq!(t.lines[0].total, Money::new(2400, Currency::Eur));
}

#[test]
fn totals_with_line_and_order_discount() {
    let mut order = base_order();
    order
        .add_line(
            OrderLine::new(
                "L1",
                Sku::new("SKU-1"),
                "A",
                2,
                Money::new(1000, Currency::Eur), // gross 2000
                1000,                             // 10% line disc = 200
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
                1,
                Money::new(1000, Currency::Eur), // gross 1000, no line disc
                0,
                TaxCategory::Reduced,
            )
            .unwrap(),
        )
        .unwrap();
    order.set_order_discount_bps(1000).unwrap(); // 10% order discount on net before order discount (2800) = 280

    let mut tax: TaxTable = BTreeMap::new();
    tax.insert(TaxCategory::Standard, 2000);
    tax.insert(TaxCategory::Reduced, 1000);

    let t = compute_totals(&order, &tax).unwrap();
    assert_eq!(t.gross_subtotal, Money::new(3000, Currency::Eur));
    assert_eq!(t.line_discount_total, Money::new(200, Currency::Eur));
    assert_eq!(t.net_before_order_discount, Money::new(2800, Currency::Eur));
    assert_eq!(t.order_discount_total, Money::new(280, Currency::Eur));
    assert_eq!(t.taxable_amount.minor + t.tax_total.minor, t.grand_total.minor);
    // Sum of line shares == order discount total
    let share_sum: i64 = t.lines.iter().map(|l| l.order_discount_share.minor).sum();
    assert_eq!(share_sum, t.order_discount_total.minor);
}

#[test]
fn tax_table_validation_and_lookup() {
    let mut tax: TaxTable = BTreeMap::new();
    tax.insert(TaxCategory::Standard, 2000);
    assert_eq!(tax_bps(&tax, TaxCategory::Standard), 2000);
    assert_eq!(tax_bps(&tax, TaxCategory::Exempt), 0);
    assert!(validate_tax_table(&tax).is_ok());

    tax.insert(TaxCategory::Reduced, -1);
    assert!(validate_tax_table(&tax).is_err());
}