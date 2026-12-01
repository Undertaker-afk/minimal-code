use depot_catalog::category::CategoryId;
use depot_catalog::import::ImportRow;
use depot_catalog::pricing::{PriceList, PriceTag};
use depot_catalog::product::{AttributeValue, Dimensions, ProductStatus, Sku};
use depot_catalog::promotion::{ApplicableOn, CartLine, Promotion, PromotionType, Stacking};
use depot_catalog::search::{SearchFilter, SearchQuery, SearchSort};
use depot_catalog::variant::OptionAxis;
use depot_catalog::{CatalogService, Currency, DomainError, Id, Money, PageRequest, Timestamp};

fn ts(ms: i64) -> Timestamp {
    Timestamp(ms)
}

fn eur(minor: i64) -> Money {
    Money::eur(minor)
}

fn seed_service() -> (CatalogService, Id<depot_catalog::ProductId>, Id<depot_catalog::ProductId>) {
    let mut svc = CatalogService::new();
    let now = ts(1_000);
    let p1 = svc
        .create_product(
            Sku::new("TSHIRT-RED-M").unwrap(),
            "Red T-Shirt".into(),
            Some("Soft cotton".into()),
            ProductStatus::Draft,
            vec![
                ("color".into(), AttributeValue::Str("red".into())),
                ("material".into(), AttributeValue::Str("cotton".into())),
            ],
            Dimensions::new(300, 200, 20),
            250,
            now,
        )
        .unwrap();
    let p2 = svc
        .create_product(
            Sku::new("MUG-BLK-001").unwrap(),
            "Black Mug".into(),
            Some("Ceramic mug".into()),
            ProductStatus::Draft,
            vec![("color".into(), AttributeValue::Str("black".into()))],
            Dimensions::new(90, 90, 110),
            400,
            now,
        )
        .unwrap();
    svc.activate_product(&p1, ts(2_000)).unwrap();
    svc.activate_product(&p2, ts(2_000)).unwrap();
    (svc, p1, p2)
}

#[test]
fn service_sku_uniqueness_enforced() {
    let mut svc = CatalogService::new();
    let now = ts(0);
    svc.create_product(
        Sku::new("SKU-001").unwrap(),
        "One".into(),
        None,
        ProductStatus::Draft,
        vec![],
        Dimensions::new(1, 1, 1),
        1,
        now,
    )
    .unwrap();
    let err = svc
        .create_product(
            Sku::new("SKU-001").unwrap(),
            "Two".into(),
            None,
            ProductStatus::Draft,
            vec![],
            Dimensions::new(1, 1, 1),
            1,
            now,
        )
        .unwrap_err();
    match err {
        DomainError::Conflict(_) => {}
        other => panic!("expected Conflict, got {other:?}"),
    }
}

#[test]
fn service_find_by_sku_and_rename() {
    let (mut svc, p1, _p2) = seed_service();
    let found = svc.find_by_sku("TSHIRT-RED-M").unwrap();
    assert_eq!(found.id.to_string(), p1.to_string());

    svc.rename_product(&p1, "Crimson T-Shirt".into(), ts(3_000))
        .unwrap();
    let p = svc.get_product(&p1).unwrap();
    assert_eq!(p.name, "Crimson T-Shirt");

    // Search index should reflect rename (reindex on active)
    let mut q = SearchQuery::with_text("Crimson");
    q.page = PageRequest::new(1, 10);
    let res = svc.search(&q);
    assert_eq!(res.total, 1);
    assert_eq!(res.items[0].name, "Crimson T-Shirt");
}

#[test]
fn service_set_attribute_reindexes() {
    let (mut svc, p1, _) = seed_service();
    svc.set_product_attribute(
        &p1,
        "season".into(),
        AttributeValue::Str("summer".into()),
        ts(3_000),
    )
    .unwrap();

    let mut q = SearchQuery::default();
    q.attribute_key = Some("season".into());
    q.attribute_value = Some("summer".into());
    let res = svc.search(&q);
    assert_eq!(res.total, 1);
    assert_eq!(res.items[0].product_id, p1.to_string());
}

#[test]
fn service_category_assignment_and_filter() {
    let (mut svc, p1, p2) = seed_service();
    let root = svc.create_category("Apparel".into(), None, ts(10)).unwrap();
    let mugs = svc.create_category("Mugs".into(), None, ts(10)).unwrap();

    svc.assign_product_category(&p1, root, ts(11)).unwrap();
    svc.assign_product_category(&p2, mugs, ts(11)).unwrap();

    let apparel = svc.products_in_category(root);
    assert_eq!(apparel.len(), 1);
    assert_eq!(apparel[0].id.to_string(), p1.to_string());

    let mut q = SearchQuery::default();
    q.category_id = Some(mugs);
    let res = svc.search(&q);
    assert_eq!(res.total, 1);
    assert_eq!(res.items[0].product_id, p2.to_string());

    // Unassign
    svc.unassign_product_category(&p2, mugs, ts(12)).unwrap();
    let res2 = svc.search(&q);
    assert_eq!(res2.total, 0);
}

#[test]
fn service_assign_category_validates_existence() {
    let (mut svc, p1, _) = seed_service();
    let err = svc
        .assign_product_category(&p1, CategoryId::new(9999), ts(5))
        .unwrap_err();
    match err {
        DomainError::NotFound { kind, .. } => assert_eq!(kind, "Category"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn service_remove_product() {
    let (mut svc, p1, p2) = seed_service();
    let removed = svc.remove_product(&p1).unwrap();
    assert_eq!(removed.id.to_string(), p1.to_string());
    assert!(svc.get_product(&p1).is_err());
    assert_eq!(svc.product_count(), 1);

    let mut q = SearchQuery::default();
    let res = svc.search(&q);
    assert_eq!(res.total, 1);
    assert_eq!(res.items[0].product_id, p2.to_string());
}

#[test]
fn service_list_by_status() {
    let mut svc = CatalogService::new();
    let now = ts(0);
    let p1 = svc
        .create_product(
            Sku::new("A-001").unwrap(),
            "A".into(),
            None,
            ProductStatus::Draft,
            vec![],
            Dimensions::new(1, 1, 1),
            1,
            now,
        )
        .unwrap();
    let _p2 = svc
        .create_product(
            Sku::new("A-002").unwrap(),
            "B".into(),
            None,
            ProductStatus::Active,
            vec![],
            Dimensions::new(1, 1, 1),
            1,
            now,
        )
        .unwrap();
    let p3 = svc
        .create_product(
            Sku::new("A-003").unwrap(),
            "C".into(),
            None,
            ProductStatus::Draft,
            vec![],
            Dimensions::new(1, 1, 1),
            1,
            now,
        )
        .unwrap();
    svc.activate_product(&p3, ts(1)).unwrap();
    svc.discontinue_product(&p3, ts(2)).unwrap();

    let drafts = svc.list_products_by_status(ProductStatus::Draft);
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].id.to_string(), p1.to_string());

    let active = svc.list_active_products();
    assert_eq!(active.len(), 1);
    let discontinued = svc.list_products_by_status(ProductStatus::Discontinued);
    assert_eq!(discontinued.len(), 1);
}

#[test]
fn service_price_resolution_and_index_refresh() {
    let (mut svc, p1, p2) = seed_service();
    let mut eur_list = PriceList::new(Currency::Eur);
    eur_list
        .add_price(
            PriceTag::new(Currency::Eur, eur(1500), None::<String>, 1, ts(0), None).unwrap(),
        )
        .unwrap();
    eur_list
        .add_price(
            PriceTag::new(Currency::Eur, eur(1200), Some("vip"), 1, ts(0), None).unwrap(),
        )
        .unwrap();
    svc.add_price_list(Currency::Eur, eur_list);

    let base = svc.resolve_price(Currency::Eur, ts(100), None, 1).unwrap();
    assert_eq!(base, eur(1500));
    let vip = svc.resolve_price(Currency::Eur, ts(100), Some("vip"), 1).unwrap();
    assert_eq!(vip, eur(1200));

    let updated = svc
        .refresh_index_prices(Currency::Eur, ts(100), None, 1)
        .unwrap();
    assert_eq!(updated, 2);

    // Verify search price filter uses indexed prices
    let mut q = SearchQuery::default();
    q.min_price_minor = Some(1400);
    q.max_price_minor = Some(1600);
    let res = svc.search(&q);
    assert_eq!(res.total, 2);

    let mut q2 = SearchQuery::default();
    q2.min_price_minor = Some(2000);
    let res2 = svc.search(&q2);
    assert_eq!(res2.total, 0);

    // price sort
    let mut q3 = SearchQuery::default();
    q3.sort = SearchSort::PriceAsc;
    let res3 = svc.search(&q3);
    assert_eq!(res3.items.len(), 2);
    // both have same indexed price 1500; tie-break by name
    assert!(res3.items[0].price_minor == Some(1500));

    // ensure setting index price on missing product errors
    let err = svc
        .set_index_price(&Id::new("prod-missing"), Some(100))
        .unwrap_err();
    match err {
        DomainError::NotFound { kind, .. } => assert_eq!(kind, "Product"),
        other => panic!("expected NotFound, got {other:?}"),
    }

    // set individual price
    svc.set_index_price(&p1, Some(999)).unwrap();
    let mut q4 = SearchQuery::default();
    q4.sort = SearchSort::PriceAsc;
    let r4 = svc.search(&q4);
    assert_eq!(r4.items[0].product_id, p1.to_string());
    let _ = p2;
}

#[test]
fn service_promotions_lifecycle() {
    let mut svc = CatalogService::new();
    let now = ts(0);
    let id = svc
        .create_promotion(
            "Launch 10%".into(),
            PromotionType::Percentage { bps: 1000 },
            Some(eur(1000)),
            ApplicableOn::EntireOrder,
            Stacking::Allow,
            now,
            None,
        )
        .unwrap();
    assert!(id.starts_with("promo-"));
    assert_eq!(svc.promotions().len(), 1);

    let cart = vec![CartLine::new(Sku::new("SKU-1").unwrap(), 2, eur(800)).unwrap()];
    let apps = svc.evaluate_promotions(&cart, ts(10)).unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].discount, eur(160));

    assert!(svc.remove_promotion(&id));
    assert!(!svc.remove_promotion(&id));
    assert!(svc.promotions().is_empty());
}

#[test]
fn service_import_conflicts_and_indexing() {
    let mut svc = CatalogService::new();
    let now = ts(0);
    svc.create_product(
        Sku::new("EXIST-001").unwrap(),
        "Existing".into(),
        None,
        ProductStatus::Active,
        vec![],
        Dimensions::new(1, 1, 1),
        1,
        now,
    )
    .unwrap();

    let rows = vec![
        ImportRow {
            sku: "EXIST-001".into(),
            name: "Dup".into(),
            description: None,
            status: "active".into(),
            weight_grams: 1,
            length_mm: 1,
            width_mm: 1,
            height_mm: 1,
            attributes: vec![],
        },
        ImportRow {
            sku: "NEW-001".into(),
            name: "New Active".into(),
            description: Some("desc".into()),
            status: "active".into(),
            weight_grams: 10,
            length_mm: 2,
            width_mm: 2,
            height_mm: 2,
            attributes: vec!["color=blue".into()],
        },
        ImportRow {
            sku: "NEW-002".into(),
            name: "New Draft".into(),
            description: None,
            status: "draft".into(),
            weight_grams: 10,
            length_mm: 2,
            width_mm: 2,
            height_mm: 2,
            attributes: vec![],
        },
    ];
    let report = svc.import_products(&rows, ts(1));
    assert_eq!(report.accepted_count(), 2);
    assert!(report.error_count() >= 1);

    // Active imported product should be searchable
    let mut q = SearchQuery::with_text("New Active");
    q.page = PageRequest::new(1, 10);
    let res = svc.search(&q);
    assert_eq!(res.total, 1);

    // Draft should not be searchable
    let q2 = SearchQuery::with_text("New Draft");
    let res2 = svc.search(&q2);
    assert_eq!(res2.total, 0);

    assert_eq!(svc.product_count(), 3);
}

#[test]
fn service_slugs_reserve_and_check() {
    let mut svc = CatalogService::new();
    let a = svc.generate_slug("Coffee Mug");
    assert_eq!(a, "coffee-mug");
    assert!(svc.slug_used("coffee-mug"));
    assert!(!svc.slug_used("tea-mug"));

    assert!(svc.reserve_slug("tea-mug"));
    assert!(svc.slug_used("tea-mug"));
    assert!(!svc.reserve_slug("tea-mug"));

    let b = svc.generate_slug("Coffee Mug");
    assert_eq!(b, "coffee-mug-2");
}

#[test]
fn service_generate_and_register_variants() {
    let mut svc = CatalogService::new();
    let now = ts(100);
    let axes = vec![
        OptionAxis::new("size", vec!["S".into(), "M".into()]).unwrap(),
        OptionAxis::new("color", vec!["Red".into(), "Blue".into()]).unwrap(),
    ];
    let ids = svc
        .generate_and_register_variants(
            "Tee",
            "TEE",
            axes,
            Dimensions::new(100, 100, 10),
            200,
            now,
        )
        .unwrap();
    assert_eq!(ids.len(), 4);
    for id in &ids {
        let p = svc.get_product(id).unwrap();
        assert_eq!(p.status, ProductStatus::Draft);
        assert!(p.name.starts_with("Tee ("));
        assert!(p.get_attribute("size").is_some());
        assert!(p.get_attribute("color").is_some());
    }
}

#[test]
fn service_summary_and_category_counts() {
    let (mut svc, p1, p2) = seed_service();
    let cat = svc.create_category("Stuff".into(), None, ts(1)).unwrap();
    svc.assign_product_category(&p1, cat, ts(2)).unwrap();
    svc.assign_product_category(&p2, cat, ts(2)).unwrap();

    let summary = svc.summary();
    assert_eq!(summary.product_count, 2);
    assert_eq!(summary.active_product_count, 2);
    assert_eq!(summary.category_count, 1);
    assert_eq!(summary.indexed_count, 2);

    let counts = svc.category_product_counts();
    assert_eq!(counts.get(&cat), Some(&2));
}

#[test]
fn service_find_by_name_contains() {
    let (svc, p1, _p2) = seed_service();
    let found = svc.find_products_by_name_contains("t-shirt");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id.to_string(), p1.to_string());

    let none = svc.find_products_by_name_contains("nonexistent");
    assert!(none.is_empty());
}

#[test]
fn service_filter_browse() {
    let (mut svc, p1, _p2) = seed_service();
    let cat = svc.create_category("Apparel".into(), None, ts(1)).unwrap();
    svc.assign_product_category(&p1, cat, ts(2)).unwrap();
    svc.set_index_price(&p1, Some(2000)).unwrap();

    let filter = SearchFilter {
        category_id: Some(cat),
        min_price_minor: Some(1000),
        max_price_minor: Some(3000),
        attribute_key: Some("color".into()),
        attribute_value: Some("red".into()),
    };
    let page = svc.filter(&filter, PageRequest::new(1, 10));
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].product_id, p1.to_string());
}

#[test]
fn service_category_path_and_move() {
    let mut svc = CatalogService::new();
    let now = ts(0);
    let root = svc.create_category("Root".into(), None, now).unwrap();
    let child = svc.create_category("Child".into(), Some(root), now).unwrap();
    let grand = svc.create_category("Grand".into(), Some(child), now).unwrap();

    let path = svc.category_path(grand).unwrap();
    assert_eq!(path.len(), 3);
    assert_eq!(path.as_slice()[0], root);
    assert_eq!(path.as_slice()[2], grand);

    // move grand under root
    svc.move_category(grand, Some(root), ts(1)).unwrap();
    let p2 = svc.category_path(grand).unwrap();
    assert_eq!(p2.len(), 2);
    assert_eq!(p2.as_slice()[0], root);
    assert_eq!(p2.as_slice()[1], grand);

    // cannot move root under grand (cycle)
    let err = svc.move_category(root, Some(grand), ts(2)).unwrap_err();
    match err {
        DomainError::Invalid { .. } | DomainError::Conflict(_) => {}
        other => panic!("expected cycle prevention error, got {other:?}"),
    }
}

#[test]
fn service_resolve_price_missing_list() {
    let svc = CatalogService::new();
    let err = svc
        .resolve_price(Currency::Usd, ts(0), None, 1)
        .unwrap_err();
    match err {
        DomainError::NotFound { kind, .. } => assert_eq!(kind, "PriceList"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn service_refresh_index_prices_missing_list() {
    let (mut svc, _, _) = seed_service();
    let err = svc
        .refresh_index_prices(Currency::Usd, ts(0), None, 1)
        .unwrap_err();
    match err {
        DomainError::NotFound { kind, .. } => assert_eq!(kind, "PriceList"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}
