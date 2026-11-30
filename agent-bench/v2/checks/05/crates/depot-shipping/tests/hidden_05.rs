use depot_shipping::parcel::{DimensionsCm, Parcel, WeightKg};

#[test]
fn hidden_05_volumetric_rounds_up_to_next_100g() {
    // 31×20×15 cm = 9300 cm³, divisor 5000
    // 9300 * 1000 / 5000 = 1860g, must round UP to the next 100g => 1900g
    let parcel = Parcel::new(
        DimensionsCm::new(31, 20, 15).unwrap(),
        WeightKg::from_grams(500).unwrap(),
    )
    .unwrap();
    assert_eq!(
        parcel.volumetric_weight_grams(5000).unwrap(),
        1900,
        "volumetric weight must round UP to the next 100g"
    );
}

#[test]
fn hidden_05_volumetric_exact_100g_unchanged() {
    // 10×10×10 cm = 1000 cm³, divisor 5000 => 200g exactly, no rounding needed
    let parcel = Parcel::new(
        DimensionsCm::new(10, 10, 10).unwrap(),
        WeightKg::from_grams(100).unwrap(),
    )
    .unwrap();
    assert_eq!(parcel.volumetric_weight_grams(5000).unwrap(), 200);
}

#[test]
fn hidden_05_billable_uses_rounded_volumetric() {
    // Volumetric raw 1860g -> rounded to 1900g; actual 500g => billable 1900g
    let parcel = Parcel::new(
        DimensionsCm::new(31, 20, 15).unwrap(),
        WeightKg::from_grams(500).unwrap(),
    )
    .unwrap();
    assert_eq!(
        parcel.billable_weight(5000).unwrap().grams(),
        1900,
        "billable weight must be max(actual, volumetric) with volumetric rounded up to 100g"
    );
}