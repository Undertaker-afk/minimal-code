use depot_core::*;

#[test]
fn money_bps_rounds_half_away() {
    assert_eq!(Money::eur(1005).apply_bps(5000).minor, 503);
    assert_eq!(Money::eur(-1005).apply_bps(5000).minor, -503);
}

#[test]
fn money_parse_and_display() {
    let m = Money::parse_decimal("12.5", Currency::Eur).unwrap();
    assert_eq!(m.minor, 1250);
    assert_eq!(m.to_string(), "12.50 EUR");
    assert!(Money::parse_decimal("1.234", Currency::Eur).is_err());
}

#[test]
fn currency_mismatch() {
    let e = Money::eur(1).checked_add(Money::new(1, Currency::Usd)).unwrap_err();
    assert_eq!(e.code(), "currency_mismatch");
}

#[test]
fn paging() {
    let p = Page::from_vec((1..=10).collect::<Vec<_>>(), PageRequest::new(2, 4));
    assert_eq!(p.items, vec![5, 6, 7, 8]);
    assert_eq!(p.total_pages(), 3);
}

#[test]
fn id_sequence() {
    let mut s = IdSequence::new("ORD");
    let a: OrderId = s.next_id();
    assert_eq!(a.as_str(), "ORD-000001");
}
