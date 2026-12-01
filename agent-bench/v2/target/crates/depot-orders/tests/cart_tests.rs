use depot_core::{Currency, DomainError, Money, Sku};
use depot_orders::cart::{Cart, CartItem};
use depot_orders::model::TaxCategory;

fn item(sku: &str, qty: i64, minor: i64) -> CartItem {
    CartItem::new(
        Sku::new(sku),
        format!("Item {sku}"),
        qty,
        Money::new(minor, Currency::Eur),
        0,
        TaxCategory::Standard,
    )
    .unwrap()
}

#[test]
fn cart_add_merge_same_sku() {
    let mut cart = Cart::new(Currency::Eur);
    cart.add_item(item("SKU-1", 2, 1000)).unwrap();
    cart.add_item(item("SKU-1", 3, 1000)).unwrap();
    assert_eq!(cart.len(), 1);
    assert_eq!(cart.get(&Sku::new("SKU-1")).unwrap().quantity, 5);
}

#[test]
fn cart_update_remove_clear() {
    let mut cart = Cart::new(Currency::Eur);
    cart.add_item(item("SKU-1", 2, 1000)).unwrap();
    cart.add_item(item("SKU-2", 1, 500)).unwrap();
    cart.update_qty(&Sku::new("SKU-1"), 4).unwrap();
    assert_eq!(cart.get(&Sku::new("SKU-1")).unwrap().quantity, 4);
    cart.update_qty(&Sku::new("SKU-2"), 0).unwrap();
    assert_eq!(cart.len(), 1);
    let removed = cart.remove_item(&Sku::new("SKU-1")).unwrap();
    assert_eq!(removed.sku, Sku::new("SKU-1"));
    assert!(cart.is_empty());
    cart.add_item(item("SKU-3", 1, 100)).unwrap();
    cart.clear();
    assert!(cart.is_empty());
}

#[test]
fn cart_totals_and_currency_mismatch() {
    let mut cart = Cart::new(Currency::Eur);
    cart.add_item(item("SKU-1", 2, 1000)).unwrap(); // 2000
    cart.add_item(CartItem::new(Sku::new("SKU-2"), "D", 1, Money::new(500, Currency::Eur), 1000, TaxCategory::Standard).unwrap()).unwrap(); // gross 500, disc 50
    assert_eq!(cart.gross_subtotal().unwrap(), Money::new(2500, Currency::Eur));
    assert_eq!(cart.line_discount_total().unwrap(), Money::new(50, Currency::Eur));
    assert_eq!(cart.net_subtotal().unwrap(), Money::new(2450, Currency::Eur));

    let bad = CartItem::new(Sku::new("SKU-3"), "X", 1, Money::new(100, Currency::Usd), 0, TaxCategory::Standard).unwrap();
    let err = cart.add_item(bad).unwrap_err();
    assert!(matches!(err, DomainError::CurrencyMismatch { .. }));
}

#[test]
fn cart_merge_carts() {
    let mut a = Cart::new(Currency::Eur);
    a.add_item(item("SKU-1", 1, 1000)).unwrap();
    let mut b = Cart::new(Currency::Eur);
    b.add_item(item("SKU-1", 2, 1000)).unwrap();
    b.add_item(item("SKU-2", 1, 500)).unwrap();
    a.merge_from(&b).unwrap();
    assert_eq!(a.get(&Sku::new("SKU-1")).unwrap().quantity, 3);
    assert_eq!(a.get(&Sku::new("SKU-2")).unwrap().quantity, 1);
    assert_eq!(a.total_quantity(), 4);
}