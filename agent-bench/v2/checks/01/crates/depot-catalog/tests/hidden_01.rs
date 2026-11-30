use depot_catalog::{ApplicableOn, CartLine, Promotion, PromotionEngine, PromotionType, Sku, Stacking};
use depot_core::{Money, Timestamp};

fn ts(ms: i64) -> Timestamp { Timestamp(ms) }
fn eur(minor: i64) -> Money { Money::eur(minor) }

#[test]
fn min_subtotal_threshold_is_inclusive() {
    let promo = Promotion::new(
        "P-THRESH",
        "Threshold discount",
        PromotionType::Percentage { bps: 1000 },
        Some(eur(2000)),
        ApplicableOn::EntireOrder,
        Stacking::Allow,
        ts(0),
        None,
    )
    .unwrap();

    let cart_below = vec![CartLine::new(Sku::new("A-001").unwrap(), 1, eur(1999)).unwrap()];
    let apps_below = PromotionEngine::evaluate(&[promo.clone()], &cart_below, ts(1)).unwrap();
    assert!(apps_below.is_empty(), "below threshold should not apply");

    let cart_exact = vec![CartLine::new(Sku::new("A-001").unwrap(), 1, eur(2000)).unwrap()];
    let apps_exact = PromotionEngine::evaluate(&[promo.clone()], &cart_exact, ts(1)).unwrap();
    assert_eq!(apps_exact.len(), 1, "exact threshold should apply");
    assert_eq!(apps_exact[0].discount, eur(200));

    let cart_above = vec![CartLine::new(Sku::new("A-001").unwrap(), 1, eur(2500)).unwrap()];
    let apps_above = PromotionEngine::evaluate(&[promo], &cart_above, ts(1)).unwrap();
    assert_eq!(apps_above.len(), 1);
    assert_eq!(apps_above[0].discount, eur(250));
}

#[test]
fn stacked_discounts_capped_at_subtotal() {
    let p1 = Promotion::new(
        "P-FIXED-60",
        "60 off",
        PromotionType::FixedAmount { amount: eur(6000) },
        None,
        ApplicableOn::EntireOrder,
        Stacking::Allow,
        ts(0),
        None,
    )
    .unwrap();
    let p2 = Promotion::new(
        "P-FIXED-70",
        "70 off",
        PromotionType::FixedAmount { amount: eur(7000) },
        None,
        ApplicableOn::EntireOrder,
        Stacking::Allow,
        ts(0),
        None,
    )
    .unwrap();

    let cart = vec![CartLine::new(Sku::new("A-001").unwrap(), 1, eur(10000)).unwrap()];

    let apps = PromotionEngine::evaluate(&[p1.clone(), p2.clone()], &cart, ts(1)).unwrap();
    let total: i64 = apps.iter().map(|a| a.discount.minor).sum();
    assert!(total <= 10000, "total discount {total} exceeds subtotal 10000");
    assert!(total >= 0);

    // order of rules must not change the effective total discount
    let apps_rev = PromotionEngine::evaluate(&[p2, p1], &cart, ts(1)).unwrap();
    let total_rev: i64 = apps_rev.iter().map(|a| a.discount.minor).sum();
    assert_eq!(total_rev, total, "discount total should not depend on rule order");
}
