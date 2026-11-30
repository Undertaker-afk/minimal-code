use depot_catalog::*;
use depot_core::{Currency, DomainError, Id, Money, Timestamp};

fn ts(ms: i64) -> Timestamp { Timestamp(ms) }

fn make_product(id: &str, sku: &str, name: &str, status: ProductStatus, now: Timestamp) -> Product {
    Product::new(
        Id::<ProductId>::new(id),
        Sku::new(sku).unwrap(),
        name,
        Some("desc"),
        status,
        vec![],
        Dimensions::new(100, 50, 20),
        500,
        now,
    ).unwrap()
}

#[test]
fn product_lifecycle() {
    let now = ts(1000);
    let mut p = make_product("p1", "ABC-001", "Widget", ProductStatus::Draft, now);
    assert!(!p.is_active());
    p.activate(ts(2000)).unwrap();
    assert!(p.is_active());
    p.discontinue(ts(3000)).unwrap();
    assert!(p.is_discontinued());
    assert_eq!(p.discontinued_at, Some(ts(3000)));
}

#[test]
fn product_invalid_transitions() {
    let now = ts(0);
    let mut p = make_product("p1", "ABC-001", "Widget", ProductStatus::Active, now);
    assert!(p.activate(ts(1)).is_err());
    let mut p2 = make_product("p2", "ABC-002", "Widget2", ProductStatus::Draft, now);
    assert!(p2.discontinue(ts(1)).is_err());
}

#[test]
fn product_attributes() {
    let now = ts(0);
    let mut p = make_product("p1", "ABC-001", "Widget", ProductStatus::Draft, now);
    p.add_attribute("color", AttributeValue::Str("red".into()), ts(1));
    p.add_attribute("weight", AttributeValue::I64(10), ts(2));
    assert_eq!(p.get_attribute("color").unwrap().as_str(), Some("red"));
    assert_eq!(p.get_attribute("weight").unwrap().as_i64(), Some(10));
    p.add_attribute("color", AttributeValue::Str("blue".into()), ts(3));
    assert_eq!(p.get_attribute("color").unwrap().as_str(), Some("blue"));
}

#[test]
fn sku_validation() {
    assert!(Sku::new("ABC-123").is_ok());
    assert!(Sku::new("AB").is_err());
    assert!(Sku::new("-ABC").is_err());
    assert!(Sku::new("ABC-").is_err());
    assert!(Sku::new("abc-123").is_err());
}

#[test]
fn category_tree_and_cycle() {
    let mut tree = CategoryTree::new();
    let now = ts(0);
    tree.insert(Category::new(CategoryId::new(1), "A", None, now).unwrap()).unwrap();
    tree.insert(Category::new(CategoryId::new(2), "B", Some(CategoryId::new(1)), now).unwrap()).unwrap();
    tree.insert(Category::new(CategoryId::new(3), "C", Some(CategoryId::new(2)), now).unwrap()).unwrap();
    let path = tree.path_to_root(CategoryId::new(3)).unwrap();
    assert_eq!(path.to_string(), "cat-1 > cat-2 > cat-3");
    let err = tree.move_category(CategoryId::new(1), Some(CategoryId::new(3)), ts(1)).unwrap_err();
    match err { DomainError::Invalid { .. } => {}, other => panic!("{other:?}") }
}

#[test]
fn category_move() {
    let mut tree = CategoryTree::new();
    let now = ts(0);
    tree.insert(Category::new(CategoryId::new(1), "R1", None, now).unwrap()).unwrap();
    tree.insert(Category::new(CategoryId::new(2), "R2", None, now).unwrap()).unwrap();
    tree.insert(Category::new(CategoryId::new(3), "C", Some(CategoryId::new(1)), now).unwrap()).unwrap();
    tree.move_category(CategoryId::new(3), Some(CategoryId::new(2)), ts(1)).unwrap();
    let path = tree.path_to_root(CategoryId::new(3)).unwrap();
    assert_eq!(path.as_slice(), &[CategoryId::new(2), CategoryId::new(3)]);
}

#[test]
fn variant_generation_deterministic() {
    let axes = vec![
        OptionAxis::new("color", vec!["RED".into(), "BLUE".into()]).unwrap(),
        OptionAxis::new("size", vec!["S".into(), "M".into()]).unwrap(),
    ];
    let v1 = VariantGenerator::new("TSHIRT", axes.clone(), ts(0)).generate_all().unwrap();
    let v2 = VariantGenerator::new("TSHIRT", axes, ts(0)).generate_all().unwrap();
    assert_eq!(v1.len(), 4);
    let s1: Vec<_> = v1.iter().map(|v| v.sku.as_str().to_string()).collect();
    let s2: Vec<_> = v2.iter().map(|v| v.sku.as_str().to_string()).collect();
    assert_eq!(s1, s2);
}

#[test]
fn pricing_resolution() {
    let mut pl = PriceList::new(Currency::Eur);
    pl.add_price(PriceTag::new(Currency::Eur, Money::eur(1000), None::<String>, 1, ts(0), None).unwrap()).unwrap();
    pl.add_price(PriceTag::new(Currency::Eur, Money::eur(900), Some("VIP"), 1, ts(0), None).unwrap()).unwrap();
    pl.add_price(PriceTag::new(Currency::Eur, Money::eur(800), None::<String>, 10, ts(0), None).unwrap()).unwrap();
    assert_eq!(pl.resolve(ts(10), Some("VIP"), 1).unwrap(), Money::eur(900));
    assert_eq!(pl.resolve(ts(10), None, 1).unwrap(), Money::eur(1000));
    assert_eq!(pl.resolve(ts(10), None, 10).unwrap(), Money::eur(800));
}

#[test]
fn pricing_validity() {
    let mut pl = PriceList::new(Currency::Eur);
    pl.add_price(PriceTag::new(Currency::Eur, Money::eur(1000), None::<String>, 1, ts(100), Some(ts(200))).unwrap()).unwrap();
    assert!(pl.resolve(ts(50), None, 1).is_err());
    assert_eq!(pl.resolve(ts(150), None, 1).unwrap(), Money::eur(1000));
    assert!(pl.resolve(ts(201), None, 1).is_err());
}

#[test]
fn promotion_percent_and_fixed() {
    let p1 = Promotion::new("P1", "10pct", PromotionType::Percentage { bps: 1000 }, None, ApplicableOn::EntireOrder, Stacking::Allow, ts(0), None).unwrap();
    let cart = vec![CartLine::new(Sku::new("A-001").unwrap(), 2, Money::eur(1000)).unwrap()];
    let apps = PromotionEngine::evaluate(&[p1], &cart, ts(1)).unwrap();
    assert_eq!(apps[0].discount, Money::eur(200));

    let p2 = Promotion::new("P2", "fixed", PromotionType::FixedAmount { amount: Money::eur(5000) }, None, ApplicableOn::EntireOrder, Stacking::Allow, ts(0), None).unwrap();
    let apps2 = PromotionEngine::evaluate(&[p2], &cart, ts(1)).unwrap();
    assert_eq!(apps2[0].discount, Money::eur(2000));
}

#[test]
fn promotion_buy_x_get_y() {
    let promo = Promotion::new("P3", "b2g1", PromotionType::BuyXGetY { buy: 2, get: 1 }, None, ApplicableOn::EntireOrder, Stacking::Allow, ts(0), None).unwrap();
    let cart = vec![CartLine::new(Sku::new("A-001").unwrap(), 3, Money::eur(500)).unwrap()];
    let apps = PromotionEngine::evaluate(&[promo], &cart, ts(1)).unwrap();
    assert_eq!(apps[0].discount, Money::eur(500));
}

#[test]
fn search_basic() {
    let mut idx = CatalogIndex::new();
    let mut p1 = make_product("p1", "RED-001", "Red Shirt", ProductStatus::Draft, ts(0));
    p1.activate(ts(1)).unwrap();
    let mut p2 = make_product("p2", "BLU-001", "Blue Pants", ProductStatus::Draft, ts(0));
    p2.activate(ts(1)).unwrap();
    idx.add_product(p1);
    idx.add_product(p2);
    let mut q = SearchQuery::default();
    q.text = Some("shirt".into());
    let res = idx.search(&q);
    assert_eq!(res.total, 1);
    assert_eq!(res.items[0].name, "Red Shirt");
}

#[test]
fn slug_and_import() {
    let mut g = SlugGenerator::new();
    assert_eq!(g.generate("Hello World!"), "hello-world");
    assert_eq!(g.generate("Hello World!"), "hello-world-2");

    let rows = vec![
        ImportRow { sku: "GOOD-001".into(), name: "Good".into(), description: None, status: "active".into(), weight_grams: 100, length_mm: 1, width_mm: 1, height_mm: 1, attributes: vec![] },
        ImportRow { sku: "bad".into(), name: "".into(), description: None, status: "unknown".into(), weight_grams: 0, length_mm: 1, width_mm: 1, height_mm: 1, attributes: vec![] },
    ];
    let report = depot_catalog::import::import_rows(&rows, ts(0));
    assert_eq!(report.accepted_count(), 1);
    assert!(report.error_count() >= 1);
}

#[test]
fn service_smoke() {
    let mut svc = CatalogService::new();
    let now = ts(1000);
    let cat = svc.create_category("Root".into(), None, now).unwrap();
    svc.create_category("Child".into(), Some(cat), now).unwrap();
    let pid = svc.create_product(Sku::new("SKU-001").unwrap(), "Test Product".into(), None::<String>, ProductStatus::Draft, vec![], Dimensions::new(10,10,10), 100, now).unwrap();
    svc.activate_product(&pid, ts(2000)).unwrap();
    let mut q = SearchQuery::default();
    q.text = Some("test".into());
    let res = svc.search(&q);
    assert_eq!(res.total, 1);
}


#[test]
fn product_set_name_and_validation() {
    let now = ts(0);
    let mut p = make_product("p1", "ABC-001", "Old", ProductStatus::Draft, now);
    p.set_name("New", ts(1)).unwrap();
    assert_eq!(p.name, "New");
    assert!(p.set_name("  ", ts(2)).is_err());
}

#[test]
fn product_dimensions_volume() {
    let d = Dimensions::new(10, 20, 30);
    assert_eq!(d.volume_cubic_mm(), 6000);
}

#[test]
fn category_path_ancestry() {
    let mut tree = CategoryTree::new();
    let now = ts(0);
    tree.insert(Category::new(CategoryId::new(1), "R", None, now).unwrap()).unwrap();
    tree.insert(Category::new(CategoryId::new(2), "C", Some(CategoryId::new(1)), now).unwrap()).unwrap();
    tree.insert(Category::new(CategoryId::new(3), "G", Some(CategoryId::new(2)), now).unwrap()).unwrap();
    let p3 = tree.path_to_root(CategoryId::new(3)).unwrap();
    assert!(p3.is_descendant_of(CategoryId::new(1)));
    assert!(p3.is_descendant_of(CategoryId::new(2)));
    let p1 = tree.path_to_root(CategoryId::new(1)).unwrap();
    assert!(p1.is_ancestor_of(&p3));
}

#[test]
fn variant_sku_sanitization() {
    let axes = vec![
        OptionAxis::new("color", vec!["Red Blue".into()]).unwrap(),
        OptionAxis::new("size", vec!["XL".into()]).unwrap(),
    ];
    let v = VariantGenerator::new("TSHIRT", axes, ts(0)).generate_all().unwrap();
    assert_eq!(v.len(), 1);
    assert!(v[0].sku.as_str().starts_with("TSHIRT-"));
    assert!(!v[0].sku.as_str().contains(' '));
}

#[test]
fn price_tag_invalid_currency_mismatch() {
    let err = PriceTag::new(Currency::Eur, Money::new(100, Currency::Usd), None::<String>, 1, ts(0), None).unwrap_err();
    match err { DomainError::Invalid { .. } => {}, other => panic!("{other:?}") }
}

#[test]
fn promotion_stacking_exclusive() {
    let p1 = Promotion::new("P1", "10pct", PromotionType::Percentage { bps: 1000 }, None, ApplicableOn::EntireOrder, Stacking::Exclusive, ts(0), None).unwrap();
    let p2 = Promotion::new("P2", "20pct", PromotionType::Percentage { bps: 2000 }, None, ApplicableOn::EntireOrder, Stacking::Exclusive, ts(0), None).unwrap();
    let cart = vec![CartLine::new(Sku::new("A-001").unwrap(), 1, Money::eur(1000)).unwrap()];
    let apps = PromotionEngine::evaluate(&[p1, p2], &cart, ts(1)).unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].discount, Money::eur(200));
}

#[test]
fn promotion_min_subtotal_guard() {
    let p = Promotion::new("P1", "10pct", PromotionType::Percentage { bps: 1000 }, Some(Money::eur(5000)), ApplicableOn::EntireOrder, Stacking::Allow, ts(0), None).unwrap();
    let cart = vec![CartLine::new(Sku::new("A-001").unwrap(), 1, Money::eur(1000)).unwrap()];
    let apps = PromotionEngine::evaluate(&[p], &cart, ts(1)).unwrap();
    assert!(apps.is_empty());
}

#[test]
fn search_pagination() {
    let mut idx = CatalogIndex::new();
    for i in 0..5 {
        let mut p = make_product(&format!("p{i}"), &format!("SKU-00{i}"), &format!("Shirt {i}"), ProductStatus::Draft, ts(0));
        p.activate(ts(1)).unwrap();
        idx.add_product(p);
    }
    let mut q = SearchQuery::default();
    q.text = Some("shirt".into());
    q.page = PageRequest::new(1, 2);
    let r1 = idx.search(&q);
    assert_eq!(r1.total, 5);
    assert_eq!(r1.items.len(), 2);
    q.page = PageRequest::new(3, 2);
    let r3 = idx.search(&q);
    assert_eq!(r3.items.len(), 1);
}

#[test]
fn import_accepts_draft_active_discontinued() {
    let rows = vec![
        ImportRow { sku: "A-001".into(), name: "A".into(), description: None, status: "draft".into(), weight_grams: 1, length_mm: 1, width_mm: 1, height_mm: 1, attributes: vec![] },
        ImportRow { sku: "A-002".into(), name: "B".into(), description: None, status: "active".into(), weight_grams: 1, length_mm: 1, width_mm: 1, height_mm: 1, attributes: vec![] },
        ImportRow { sku: "A-003".into(), name: "C".into(), description: None, status: "discontinued".into(), weight_grams: 1, length_mm: 1, width_mm: 1, height_mm: 1, attributes: vec![] },
    ];
    let report = depot_catalog::import::import_rows(&rows, ts(0));
    assert_eq!(report.accepted_count(), 3);
    assert_eq!(report.error_count(), 0);
}

#[test]
fn service_variant_generation() {
    let svc = CatalogService::new();
    let axes = vec![OptionAxis::new("size", vec!["S".into(), "M".into()]).unwrap()];
    let vars = svc.generate_variants("TEE", axes, ts(0)).unwrap();
    assert_eq!(vars.len(), 2);
}
