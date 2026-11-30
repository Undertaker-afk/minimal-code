use depot_core::{Currency, DomainError, Money, OrderId, Sku, Timestamp};
use depot_orders::model::{CustomerAddress, Order, OrderLine, TaxCategory};
use depot_orders::state::OrderState;

#[test]
fn test_customer_address_new_valid() {
    let addr = CustomerAddress::new(
        "Acme Corp",
        "123 Main St",
        Some("Suite 100".into()),
        "Springfield",
        Some("KS".into()),
        "62704",
        "US",
    )
    .unwrap();
    assert_eq!(addr.name, "Acme Corp");
    assert_eq!(addr.line1, "123 Main St");
    assert_eq!(addr.line2.as_deref(), Some("Suite 100"));
    assert_eq!(addr.city, "Springfield");
    assert_eq!(addr.region.as_deref(), Some("KS"));
    assert_eq!(addr.postal_code, "62704");
    assert_eq!(addr.country, "US");
    assert_eq!(
        addr.single_line(),
        "123 Main St, Suite 100, Springfield, KS, 62704, US"
    );
}

#[test]
fn test_customer_address_empty_name_rejected() {
    let res = CustomerAddress::new("", "123 Main St", None, "Springfield", None, "62704", "US");
    assert!(matches!(res, Err(DomainError::Invalid { .. })));
}

#[test]
fn test_customer_address_invalid_country_rejected() {
    let res = CustomerAddress::new(
        "Acme Corp",
        "123 Main St",
        None,
        "Springfield",
        None,
        "62704",
        "UnitedStates",
    );
    assert!(res.is_err());
}

#[test]
fn test_order_line_new_and_amounts() {
    let line = OrderLine::new(
        "line-1",
        Sku::new("SKU-123"),
        "Widget",
        3,
        Money::new(1500, Currency::Eur),
        1000,
        TaxCategory::Standard,
    )
    .unwrap();
    assert_eq!(line.line_id, "line-1");
    assert_eq!(line.quantity, 3);
    assert_eq!(line.gross(), Money::new(4500, Currency::Eur));
    assert_eq!(line.discount_amount(), Money::new(450, Currency::Eur));
    assert_eq!(line.net_before_tax(), Money::new(4050, Currency::Eur));
}

#[test]
fn test_order_line_invalid_quantity() {
    let res = OrderLine::new(
        "line-1",
        Sku::new("SKU-123"),
        "Widget",
        0,
        Money::new(1500, Currency::Eur),
        100,
        TaxCategory::Standard,
    );
    assert!(res.is_err());
}

#[test]
fn test_order_line_invalid_discount_bps() {
    let res = OrderLine::new(
        "line-1",
        Sku::new("SKU-123"),
        "Widget",
        3,
        Money::new(1500, Currency::Eur),
        10_001,
        TaxCategory::Standard,
    );
    assert!(res.is_err());
}

#[test]
fn test_order_new_draft() {
    let addr =
        CustomerAddress::new("Acme", "123 Main", None, "Springfield", None, "62704", "US").unwrap();
    let order = Order::new(
        OrderId::new("ORD-000001"),
        depot_core::CustomerId::new("CUST-000001"),
        Currency::Eur,
        addr.clone(),
        addr,
        Timestamp::from_millis(1000),
    )
    .unwrap();
    assert_eq!(order.state, OrderState::Draft);
    assert!(order.lines.is_empty());
    assert_eq!(order.customer_id.as_str(), "CUST-000001");
    assert_eq!(order.id.to_string(), "ORD-000001");
    assert_eq!(order.total_quantity(), 0);
    assert!(order.is_empty());
}

#[test]
fn test_order_add_and_remove_line() {
    let addr =
        CustomerAddress::new("Acme", "123 Main", None, "Springfield", None, "62704", "US").unwrap();
    let mut order = Order::new(
        OrderId::new("ORD-000001"),
        depot_core::CustomerId::new("CUST-000001"),
        Currency::Eur,
        addr.clone(),
        addr,
        Timestamp::from_millis(1000),
    )
    .unwrap();

    let line = OrderLine::new(
        "line-1",
        Sku::new("SKU-123"),
        "Widget",
        2,
        Money::new(1000, Currency::Eur),
        100,
        TaxCategory::Standard,
    )
    .unwrap();
    order.add_line(line).unwrap();
    assert_eq!(order.total_quantity(), 2);
    assert!(!order.is_empty());

    let removed = order.remove_line("line-1").unwrap();
    assert_eq!(removed.line_id, "line-1");
    assert!(order.lines.is_empty());
}

#[test]
fn test_order_duplicate_line_rejected() {
    let addr =
        CustomerAddress::new("Acme", "123 Main", None, "Springfield", None, "62704", "US").unwrap();
    let mut order = Order::new(
        OrderId::new("ORD-000001"),
        depot_core::CustomerId::new("CUST-000001"),
        Currency::Eur,
        addr.clone(),
        addr,
        Timestamp::from_millis(1000),
    )
    .unwrap();
    let line1 = OrderLine::new(
        "line-1",
        Sku::new("SKU-123"),
        "Widget",
        2,
        Money::new(1000, Currency::Eur),
        0,
        TaxCategory::Standard,
    )
    .unwrap();
    order.add_line(line1).unwrap();
    let line2 = OrderLine::new(
        "line-1",
        Sku::new("SKU-456"),
        "Gadget",
        1,
        Money::new(2000, Currency::Eur),
        0,
        TaxCategory::Standard,
    )
    .unwrap();
    let res = order.add_line(line2);
    assert!(matches!(res, Err(DomainError::Invalid { .. })));
}

#[test]
fn test_order_currency_mismatch_rejected() {
    let addr =
        CustomerAddress::new("Acme", "123 Main", None, "Springfield", None, "62704", "US").unwrap();
    let mut order = Order::new(
        OrderId::new("ORD-000001"),
        depot_core::CustomerId::new("CUST-000001"),
        Currency::Eur,
        addr.clone(),
        addr,
        Timestamp::from_millis(1000),
    )
    .unwrap();
    let line = OrderLine::new(
        "line-1",
        Sku::new("SKU-123"),
        "Widget",
        1,
        Money::new(1000, Currency::Usd),
        0,
        TaxCategory::Standard,
    )
    .unwrap();
    let res = order.add_line(line);
    assert!(matches!(res, Err(DomainError::CurrencyMismatch { .. })));
}

#[test]
fn test_tax_category_parse_and_display() {
    assert_eq!(TaxCategory::parse("standard").unwrap(), TaxCategory::Standard);
    assert_eq!(TaxCategory::parse("reduced").unwrap(), TaxCategory::Reduced);
    assert_eq!(TaxCategory::parse("exempt").unwrap(), TaxCategory::Exempt);
    assert!(TaxCategory::parse("invalid").is_err());
    assert_eq!(TaxCategory::Standard.as_str(), "standard");
}