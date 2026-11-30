//! Integration tests for depot-shipping.

use depot_core::{Clock, FixedClock, Money, ShipmentId, Sku, Timestamp};
use depot_shipping::address::{normalize_postal_code, validate_postal_code, Address, CountryCode};
use depot_shipping::carrier::{Carrier, CarrierServiceLevel, QuoteRequest, SurchargeKind};
use depot_shipping::carriers::{default_carriers, dhl_europe, dpd_road};
use depot_shipping::label::{Label, TrackingNumber};
use depot_shipping::packing::{
    default_box_catalog, pack_first_fit_decreasing, BoxSpec, PackedShipment, PackingItem, PackingRequest,
};
use depot_shipping::parcel::{DimensionsCm, Parcel, WeightKg};
use depot_shipping::rate::{RateShopper, ShoppingCriteria};
use depot_shipping::tracking::{TrackingEvent, TrackingStatus, TrackingTimeline};
use depot_shipping::transit::{sample_holidays, BusinessCalendar, CalendarDate, TransitEstimate};
use depot_shipping::zone::{western_europe_table, Zone, ZoneTable};



fn sample_address_de() -> Address {
    Address::new(
        "Acme GmbH",
        "Hauptstr. 1",
        Some("Building B".to_string()),
        "Berlin",
        Some("BE".to_string()),
        "10115",
        CountryCode::DE,
    )
    .unwrap()
}

fn sample_address_fr() -> Address {
    Address::new("Acme FR", "10 Rue de Rivoli", None, "Paris", None, "75001", CountryCode::FR).unwrap()
}

fn sample_parcel() -> Parcel {
    Parcel::new(DimensionsCm::new(30, 20, 10).unwrap(), WeightKg::from_grams(1_200).unwrap()).unwrap()
}

#[test]
fn address_normalization_and_validation() {
    let addr = Address::new(
        "  Acme  Inc ",
        "  1  Main\tSt ",
        Some(" Suite  2 ".to_string()),
        " New  York ",
        Some(" NY ".to_string()),
        "10001-1234",
        CountryCode::US,
    )
    .unwrap();
    assert_eq!(addr.name, "Acme Inc");
    assert_eq!(addr.line1, "1 Main St");
    assert_eq!(addr.line2.as_deref(), Some("Suite 2"));
    assert_eq!(addr.city, "New York");
    assert_eq!(addr.region.as_deref(), Some("NY"));
    assert_eq!(addr.postal_code, "10001-1234");
    assert_eq!(normalize_postal_code("sw1a1aa", CountryCode::GB), "SW1A 1AA");
    validate_postal_code("8001", CountryCode::CH).unwrap();
    assert!(validate_postal_code("800", CountryCode::CH).is_err());
    assert!(validate_postal_code("1234 SA", CountryCode::NL).is_err());
}

#[test]
fn parcel_volumetric_and_billable_weight() {
    let parcel = sample_parcel();
    assert_eq!(parcel.volumetric_weight_grams(5000).unwrap(), 1_200);
    assert_eq!(parcel.billable_weight(5000).unwrap().grams(), 1_200);
    let light_big = Parcel::new(DimensionsCm::new(60, 40, 40).unwrap(), WeightKg::from_grams(2_000).unwrap()).unwrap();
    assert_eq!(light_big.volumetric_weight_grams(5000).unwrap(), 19_200);
    assert_eq!(light_big.billable_weight(5000).unwrap().grams(), 19_200);
}

#[test]
fn packing_first_fit_decreasing_is_deterministic() {
    let boxes = default_box_catalog().unwrap();
    let items = vec![
        PackingItem::new(Sku::new("SKU-A"), DimensionsCm::new(10, 10, 10).unwrap(), WeightKg::from_grams(500).unwrap())
            .unwrap()
            .with_quantity(3)
            .unwrap(),
        PackingItem::new(Sku::new("SKU-B"), DimensionsCm::new(20, 15, 10).unwrap(), WeightKg::from_grams(800).unwrap())
            .unwrap()
            .with_quantity(2)
            .unwrap(),
    ];
    let req = PackingRequest::new(boxes.clone(), items.clone()).unwrap();
    let a = pack_first_fit_decreasing(&req).unwrap();
    let b = pack_first_fit_decreasing(&req).unwrap();
    assert_eq!(a, b);
    assert!(a.box_count() >= 1);
    assert_eq!(a.total_items, 5);
}

#[test]
fn packing_respects_weight_limit_and_ship_alone() {
    let boxes = vec![
        BoxSpec::new(
            "SMALL",
            DimensionsCm::new(30, 30, 30).unwrap(),
            WeightKg::from_grams(100).unwrap(),
            WeightKg::from_grams(2_000).unwrap(),
        )
        .unwrap(),
    ];
    let heavy1 = PackingItem::new(Sku::new("H-1"), DimensionsCm::new(10, 10, 10).unwrap(), WeightKg::from_grams(1_200).unwrap()).unwrap();
    let heavy2 = PackingItem::new(Sku::new("H-2"), DimensionsCm::new(10, 10, 10).unwrap(), WeightKg::from_grams(1_200).unwrap()).unwrap();
    let packed: PackedShipment = pack_first_fit_decreasing(&PackingRequest::new(boxes.clone(), vec![heavy1, heavy2]).unwrap()).unwrap();
    assert_eq!(packed.box_count(), 2);

    let alone = PackingItem::new(Sku::new("ALONE"), DimensionsCm::new(5, 5, 5).unwrap(), WeightKg::from_grams(100).unwrap())
        .unwrap()
        .with_ship_alone(true);
    let normal = PackingItem::new(Sku::new("N-1"), DimensionsCm::new(5, 5, 5).unwrap(), WeightKg::from_grams(100).unwrap()).unwrap();
    let packed = pack_first_fit_decreasing(&PackingRequest::new(boxes, vec![normal, alone]).unwrap()).unwrap();
    let alone_box = packed.boxes.iter().find(|b| b.items.iter().any(|i| i.sku.as_str() == "ALONE")).unwrap();
    assert_eq!(alone_box.item_count(), 1);
}

#[test]
fn zone_lookup_and_transit_estimate() {
    let table: ZoneTable = western_europe_table("DHL", CountryCode::DE).unwrap();
    assert_eq!(table.zone_for(CountryCode::DE).unwrap(), Zone::Domestic);
    assert_eq!(table.zone_for(CountryCode::AT).unwrap(), Zone::Regional);
    assert_eq!(table.zone_for(CountryCode::US).unwrap(), Zone::International(1));

    let mut cal = BusinessCalendar::new();
    let holidays = sample_holidays(2026).unwrap();
    for d in holidays.iter() {
        cal.add_holiday(d);
    }
    let ship = Timestamp::from_millis(CalendarDate::new(2026, 12, 24).unwrap().day_index() * 86_400_000);
    let est = TransitEstimate::from_timestamp(ship, 2, &cal);
    assert_eq!(est.delivery_date, CalendarDate::new(2026, 12, 29).unwrap());
}

#[test]
fn carrier_quotes_have_surcharges_and_totals() {
    let carrier = dhl_europe().unwrap();
    let mut parcel = sample_parcel().with_fragile(true);
    parcel = parcel.with_declared_value(80_000).unwrap();
    let req = QuoteRequest::new(
        CountryCode::DE,
        CountryCode::DE,
        parcel,
        CarrierServiceLevel::Standard,
        Timestamp::from_millis(0),
        "10115",
    )
    .with_remote_area(true);
    let quote = carrier.quote(&req).unwrap();
    assert!(quote.surcharges.iter().any(|s| s.kind == SurchargeKind::Fuel));
    assert!(quote.surcharges.iter().any(|s| s.kind == SurchargeKind::RemoteArea));
    assert!(quote.surcharges.iter().any(|s| s.kind == SurchargeKind::FragileHandling));
    assert!(quote.surcharges.iter().any(|s| s.kind == SurchargeKind::Insurance));
    let recomputed = depot_shipping::carrier::CarrierQuote::compute_total(quote.base_charge, &quote.surcharges).unwrap();
    assert_eq!(recomputed, quote.total_charge);
}

#[test]
fn rate_shopping_selects_cheapest_and_fastest() {
    let mut shopper = RateShopper::new();
    for c in default_carriers().unwrap() {
        shopper.add_carrier(c);
    }
    let req = QuoteRequest::new(
        CountryCode::DE,
        CountryCode::FR,
        sample_parcel(),
        CarrierServiceLevel::Standard,
        Timestamp::from_millis(0),
        "75001",
    );
    let cheapest = shopper.shop(&req, ShoppingCriteria::Cheapest).unwrap();
    let cheapest_minor = cheapest.considered.iter().map(|q| q.total_charge.minor).min().unwrap();
    assert_eq!(cheapest.selected.total_charge.minor, cheapest_minor);

    let fastest = shopper
        .shop_services(
            &req,
            &[CarrierServiceLevel::Economy, CarrierServiceLevel::Express, CarrierServiceLevel::Overnight],
            ShoppingCriteria::Fastest,
        )
        .unwrap();
    let min_days = fastest.considered.iter().map(|q| q.transit_business_days).min().unwrap();
    assert_eq!(fastest.selected.transit_business_days, min_days);
}

#[test]
fn tracking_timeline_derives_status_and_rejects_invalid_transitions() {
    let mut timeline = TrackingTimeline::new(ShipmentId::new("SHP-1"), "TRK1").unwrap();
    timeline
        .push(TrackingEvent::new(Timestamp::from_millis(10), TrackingStatus::LabelCreated, "label").unwrap())
        .unwrap();
    timeline
        .push(TrackingEvent::new(Timestamp::from_millis(20), TrackingStatus::PickedUp, "pickup").unwrap())
        .unwrap();
    timeline
        .push(
            TrackingEvent::new(Timestamp::from_millis(30), TrackingStatus::InTransit, "in transit")
                .unwrap()
                .with_location("Berlin HUB"),
        )
        .unwrap();
    timeline
        .push(TrackingEvent::new(Timestamp::from_millis(40), TrackingStatus::OutForDelivery, "out").unwrap())
        .unwrap();
    timeline
        .push(TrackingEvent::new(Timestamp::from_millis(50), TrackingStatus::Delivered, "delivered").unwrap())
        .unwrap();
    assert_eq!(timeline.current_status(), Some(TrackingStatus::Delivered));
    assert!(timeline.is_terminal());
    let err = timeline
        .push(TrackingEvent::new(Timestamp::from_millis(60), TrackingStatus::InTransit, "bad").unwrap())
        .unwrap_err();
    assert!(matches!(err, depot_core::DomainError::InvalidTransition { .. }));
}

#[test]
fn tracking_number_and_label_are_deterministic() {
    let id = ShipmentId::new("SHP-42");
    let tn1 = TrackingNumber::generate("UPS", &id, 7).unwrap();
    let tn2 = TrackingNumber::generate("UPS", &id, 7).unwrap();
    assert_eq!(tn1, tn2);
    let tn3 = TrackingNumber::generate("UPS", &id, 8).unwrap();
    assert_ne!(tn1, tn3);
    let parsed = TrackingNumber::parse(tn1.as_str()).unwrap();
    assert_eq!(parsed, tn1);

    let clock = FixedClock::new(Timestamp::from_millis(1_700_000_000_000));
    let label = Label::render_text(
        tn1.clone(),
        "UPS",
        CarrierServiceLevel::Express,
        sample_address_de(),
        sample_address_fr(),
        clock.now(),
        1200,
        Some("ORD-99"),
    )
    .unwrap();
    assert!(label.content.contains("DEPOT SHIPPING LABEL"));
    assert!(label.content.contains(tn1.as_str()));
    assert!(label.content.contains("Acme GmbH"));
    assert!(label.content.contains("Acme FR"));
    assert!(label.content.contains("TRACKING-BARCODE"));
}

#[test]
fn quote_request_service_unsupported_is_invalid() {
    let carrier = dpd_road().unwrap();
    let req = QuoteRequest::new(
        CountryCode::DE,
        CountryCode::DE,
        sample_parcel(),
        CarrierServiceLevel::Overnight,
        Timestamp::from_millis(0),
        "10115",
    );
    let err = carrier.quote(&req).unwrap_err();
    assert_eq!(err.code(), "invalid");
}
