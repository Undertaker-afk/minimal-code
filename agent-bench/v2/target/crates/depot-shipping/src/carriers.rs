//! Concrete carrier implementations with static in-memory rate tables.
//!
//! The carriers are deterministic and do not perform network or file I/O.
//! Rates are intentionally simple but realistic: base charge by zone and
//! billable-weight bracket, plus fuel/oversize/remote/fragile surcharges.

use crate::carrier::{
    fragile_surcharge, fuel_surcharge, oversize_surcharge, remote_area_surcharge, Carrier,
    CarrierQuote, CarrierServiceLevel, QuoteRequest, ShipmentSurcharge,
};
use crate::transit::BusinessCalendar;
use crate::zone::{western_europe_table, Zone, ZoneTable};
use depot_core::{Currency, DomainError, DomainResult, Money};

/// A rate row for a specific zone and service level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateRow {
    /// Zone covered.
    pub zone: Zone,
    /// Service level covered.
    pub service: CarrierServiceLevel,
    /// Inclusive upper bound for billable weight in grams.
    pub max_weight_grams: u32,
    /// Base charge.
    pub base: Money,
}

/// Static carrier configuration.
#[derive(Clone)]
pub struct StaticCarrier {
    code: String,
    name: String,
    currency: Currency,
    supported: Vec<CarrierServiceLevel>,
    zones: ZoneTable,
    rates: Vec<RateRow>,
    fuel_bps: i64,
    oversize_threshold_cm: u32,
    oversize_surcharge_minor: i64,
    remote_surcharge_minor: i64,
    fragile_surcharge_minor: i64,
    volumetric_divisor: u32,
    transit_days: Vec<(CarrierServiceLevel, Zone, u32)>,
}

impl StaticCarrier {
    /// Looks up the base rate for a zone/service/weight.
    pub fn base_rate(&self, zone: Zone, service: CarrierServiceLevel, billable_grams: u32) -> DomainResult<Money> {
        let mut candidates: Vec<&RateRow> = self
            .rates
            .iter()
            .filter(|r| r.zone == zone && r.service == service && billable_grams <= r.max_weight_grams)
            .collect();
        candidates.sort_by_key(|r| r.max_weight_grams);
        if let Some(row) = candidates.first() {
            return Ok(row.base);
        }
        // If above max bracket, use largest bracket and add per-kg overage.
        let mut same: Vec<&RateRow> = self
            .rates
            .iter()
            .filter(|r| r.zone == zone && r.service == service)
            .collect();
        same.sort_by_key(|r| r.max_weight_grams);
        let last = same.last().ok_or_else(|| {
            DomainError::not_found(
                "rate",
                format!("{}:{}:{}", self.code, zone, service.code()),
            )
        })?;
        let over_grams = billable_grams.saturating_sub(last.max_weight_grams) as i64;
        let over_kg = (over_grams + 999) / 1000;
        let per_kg = overage_per_kg(service, self.currency);
        let extra = per_kg.times(over_kg);
        last.base.checked_add(extra)
    }

    fn transit_days_for(&self, service: CarrierServiceLevel, zone: Zone) -> u32 {
        self.transit_days
            .iter()
            .find(|(s, z, _)| *s == service && *z == zone)
            .map(|(_, _, d)| *d)
            .unwrap_or_else(|| default_transit_days(service, zone))
    }

    fn build_surcharges(&self, request: &QuoteRequest, base: Money) -> Vec<ShipmentSurcharge> {
        let mut out = Vec::new();
        out.push(fuel_surcharge(base, self.fuel_bps));
        if let Some(s) = oversize_surcharge(
            self.currency,
            self.oversize_surcharge_minor,
            self.oversize_threshold_cm,
            request.parcel.dimensions.longest_side_cm(),
        ) {
            out.push(s);
        }
        if let Some(s) = remote_area_surcharge(self.currency, self.remote_surcharge_minor, request.remote_area) {
            out.push(s);
        }
        if let Some(s) = fragile_surcharge(self.currency, self.fragile_surcharge_minor, request.parcel.fragile) {
            out.push(s);
        }
        if let Some(value) = request.parcel.declared_value_minor {
            if value > 50_000 {
                // Insurance: 1.5% of declared value above 500.00, min 5.00.
                let insured = value - 50_000;
                let amount = Money::new(insured, self.currency).apply_bps(150);
                let amount = if amount.minor < 500 { Money::new(500, self.currency) } else { amount };
                out.push(ShipmentSurcharge::new(
                    crate::carrier::SurchargeKind::Insurance,
                    amount,
                    "declared value insurance".to_string(),
                ));
            }
        }
        out
    }
}

impl std::fmt::Debug for StaticCarrier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaticCarrier")
            .field("code", &self.code)
            .field("name", &self.name)
            .field("currency", &self.currency)
            .finish()
    }
}

impl Carrier for StaticCarrier {
    fn code(&self) -> &str {
        &self.code
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn supported_services(&self) -> &[CarrierServiceLevel] {
        &self.supported
    }

    fn quote(&self, request: &QuoteRequest) -> DomainResult<CarrierQuote> {
        if !self.supports_service(request.service) {
            return Err(DomainError::invalid(
                "service",
                format!("carrier {} does not support {}", self.code, request.service),
            ));
        }
        request.parcel.validate()?;
        let zone = self.zones.zone_for(request.destination)?;
        let billable = request.parcel.billable_weight(self.volumetric_divisor)?;
        let base = self.base_rate(zone, request.service, billable.grams())?;
        let surcharges = self.build_surcharges(request, base);
        let total = CarrierQuote::compute_total(base, &surcharges)?;
        let transit = self.transit_days_for(request.service, zone);
        // Ensure transit calculation is exercised by calendar-aware estimate in higher layers;
        // quote keeps business-day count for shopping. We still validate the calendar conversion.
        let _calendar = BusinessCalendar::new();
        let _ = crate::transit::TransitEstimate::from_timestamp(request.shipped_at, transit, &_calendar);
        Ok(CarrierQuote {
            carrier_code: self.code.clone(),
            carrier_name: self.name.clone(),
            service: request.service,
            zone,
            base_charge: base,
            surcharges,
            total_charge: total,
            transit_business_days: transit,
            billable_weight_grams: billable.grams(),
        })
    }
}



fn overage_per_kg(service: CarrierServiceLevel, currency: Currency) -> Money {
    let minor = match service {
        CarrierServiceLevel::Economy => 120,
        CarrierServiceLevel::Standard => 180,
        CarrierServiceLevel::Express => 260,
        CarrierServiceLevel::Overnight => 390,
    };
    Money::new(minor, currency)
}

fn default_transit_days(service: CarrierServiceLevel, zone: Zone) -> u32 {
    let base = match service {
        CarrierServiceLevel::Economy => 5,
        CarrierServiceLevel::Standard => 3,
        CarrierServiceLevel::Express => 2,
        CarrierServiceLevel::Overnight => 1,
    };
    let zone_add = match zone {
        Zone::Domestic => 0,
        Zone::Regional => 1,
        Zone::International(n) => 2 + n as u32,
    };
    base + zone_add
}

fn add_standard_rows(rates: &mut Vec<RateRow>, currency: Currency, zone: Zone, economy: [i64; 5], standard: [i64; 5], express: [i64; 5]) {
    let brackets = [1_000u32, 2_000, 5_000, 10_000, 20_000];
    for (i, max_w) in brackets.into_iter().enumerate() {
        rates.push(RateRow { zone, service: CarrierServiceLevel::Economy, max_weight_grams: max_w, base: Money::new(economy[i], currency) });
        rates.push(RateRow { zone, service: CarrierServiceLevel::Standard, max_weight_grams: max_w, base: Money::new(standard[i], currency) });
        rates.push(RateRow { zone, service: CarrierServiceLevel::Express, max_weight_grams: max_w, base: Money::new(express[i], currency) });
    }
}

/// DHL-like European carrier.
pub fn dhl_europe() -> DomainResult<StaticCarrier> {
    let currency = Currency::Eur;
    let zones = western_europe_table("DHL", crate::address::CountryCode::DE)?;
    let mut rates = Vec::new();
    add_standard_rows(&mut rates, currency, Zone::Domestic, [590, 690, 890, 1190, 1590], [790, 890, 1090, 1490, 1990], [1290, 1490, 1790, 2290, 2990]);
    add_standard_rows(&mut rates, currency, Zone::Regional, [990, 1190, 1490, 1890, 2490], [1290, 1490, 1890, 2390, 3190], [1890, 2190, 2690, 3390, 4290]);
    add_standard_rows(&mut rates, currency, Zone::International(1), [1490, 1790, 2290, 2990, 3990], [1890, 2290, 2890, 3790, 4990], [2790, 3290, 3990, 4990, 6490]);
    let transit_days = vec![
        (CarrierServiceLevel::Economy, Zone::Domestic, 3),
        (CarrierServiceLevel::Standard, Zone::Domestic, 2),
        (CarrierServiceLevel::Express, Zone::Domestic, 1),
        (CarrierServiceLevel::Economy, Zone::Regional, 4),
        (CarrierServiceLevel::Standard, Zone::Regional, 3),
        (CarrierServiceLevel::Express, Zone::Regional, 2),
        (CarrierServiceLevel::Economy, Zone::International(1), 6),
        (CarrierServiceLevel::Standard, Zone::International(1), 4),
        (CarrierServiceLevel::Express, Zone::International(1), 3),
    ];
    Ok(StaticCarrier {
        code: "DHL".to_string(),
        name: "DHL Europe".to_string(),
        currency,
        supported: vec![CarrierServiceLevel::Economy, CarrierServiceLevel::Standard, CarrierServiceLevel::Express],
        zones,
        rates,
        fuel_bps: 1200,
        oversize_threshold_cm: 120,
        oversize_surcharge_minor: 2400,
        remote_surcharge_minor: 950,
        fragile_surcharge_minor: 600,
        volumetric_divisor: 5000,
        transit_days,
    })
}

/// UPS-like carrier with overnight option.
pub fn ups_worldwide() -> DomainResult<StaticCarrier> {
    let currency = Currency::Eur;
    let mut zones = western_europe_table("UPS", crate::address::CountryCode::DE)?;
    // UPS treats US/GB as international zone 2 in this simplified model.
    zones.insert(crate::address::CountryCode::US, Zone::International(2));
    zones.insert(crate::address::CountryCode::GB, Zone::International(2));
    let mut rates = Vec::new();
    add_standard_rows(&mut rates, currency, Zone::Domestic, [690, 790, 990, 1290, 1690], [890, 990, 1190, 1590, 2190], [1390, 1590, 1990, 2590, 3290]);
    add_standard_rows(&mut rates, currency, Zone::Regional, [1090, 1290, 1590, 1990, 2690], [1390, 1590, 1990, 2590, 3390], [1990, 2290, 2890, 3590, 4590]);
    add_standard_rows(&mut rates, currency, Zone::International(1), [1590, 1890, 2390, 3090, 4190], [1990, 2390, 2990, 3890, 5190], [2890, 3390, 4190, 5290, 6790]);
    add_standard_rows(&mut rates, currency, Zone::International(2), [1990, 2390, 2990, 3890, 5190], [2490, 2990, 3690, 4790, 6290], [3490, 4190, 5190, 6590, 8490]);
    // Add overnight rows.
    for (zone, base) in [(Zone::Domestic, 2500i64), (Zone::Regional, 3500i64), (Zone::International(1), 5500i64), (Zone::International(2), 7500i64)] {
        let brackets = [1_000u32, 2_000, 5_000, 10_000, 20_000];
        let mult = [100i64, 120, 150, 190, 240];
        for (i, max_w) in brackets.into_iter().enumerate() {
            rates.push(RateRow { zone, service: CarrierServiceLevel::Overnight, max_weight_grams: max_w, base: Money::new(base * mult[i] / 100, currency) });
        }
    }
    let transit_days = vec![
        (CarrierServiceLevel::Economy, Zone::Domestic, 3),
        (CarrierServiceLevel::Standard, Zone::Domestic, 2),
        (CarrierServiceLevel::Express, Zone::Domestic, 1),
        (CarrierServiceLevel::Overnight, Zone::Domestic, 1),
        (CarrierServiceLevel::Economy, Zone::Regional, 4),
        (CarrierServiceLevel::Standard, Zone::Regional, 3),
        (CarrierServiceLevel::Express, Zone::Regional, 2),
        (CarrierServiceLevel::Overnight, Zone::Regional, 1),
        (CarrierServiceLevel::Economy, Zone::International(1), 7),
        (CarrierServiceLevel::Standard, Zone::International(1), 5),
        (CarrierServiceLevel::Express, Zone::International(1), 3),
        (CarrierServiceLevel::Overnight, Zone::International(1), 2),
        (CarrierServiceLevel::Economy, Zone::International(2), 8),
        (CarrierServiceLevel::Standard, Zone::International(2), 6),
        (CarrierServiceLevel::Express, Zone::International(2), 4),
        (CarrierServiceLevel::Overnight, Zone::International(2), 2),
    ];
    Ok(StaticCarrier {
        code: "UPS".to_string(),
        name: "UPS Worldwide".to_string(),
        currency,
        supported: vec![
            CarrierServiceLevel::Economy,
            CarrierServiceLevel::Standard,
            CarrierServiceLevel::Express,
            CarrierServiceLevel::Overnight,
        ],
        zones,
        rates,
        fuel_bps: 1350,
        oversize_threshold_cm: 100,
        oversize_surcharge_minor: 2900,
        remote_surcharge_minor: 1250,
        fragile_surcharge_minor: 750,
        volumetric_divisor: 5000,
        transit_days,
    })
}

/// DPD-like road carrier, economy/standard focused.
pub fn dpd_road() -> DomainResult<StaticCarrier> {
    let currency = Currency::Eur;
    let zones = western_europe_table("DPD", crate::address::CountryCode::DE)?;
    let mut rates = Vec::new();
    add_standard_rows(&mut rates, currency, Zone::Domestic, [490, 590, 790, 990, 1390], [690, 790, 990, 1290, 1790], [1190, 1390, 1690, 2190, 2890]);
    add_standard_rows(&mut rates, currency, Zone::Regional, [890, 1090, 1390, 1790, 2390], [1190, 1390, 1790, 2290, 2990], [1790, 2090, 2590, 3290, 4190]);
    add_standard_rows(&mut rates, currency, Zone::International(1), [1390, 1690, 2190, 2890, 3890], [1790, 2190, 2790, 3690, 4890], [2690, 3190, 3890, 4890, 6390]);
    let transit_days = vec![
        (CarrierServiceLevel::Economy, Zone::Domestic, 4),
        (CarrierServiceLevel::Standard, Zone::Domestic, 2),
        (CarrierServiceLevel::Express, Zone::Domestic, 1),
        (CarrierServiceLevel::Economy, Zone::Regional, 5),
        (CarrierServiceLevel::Standard, Zone::Regional, 3),
        (CarrierServiceLevel::Express, Zone::Regional, 2),
        (CarrierServiceLevel::Economy, Zone::International(1), 7),
        (CarrierServiceLevel::Standard, Zone::International(1), 5),
        (CarrierServiceLevel::Express, Zone::International(1), 3),
    ];
    Ok(StaticCarrier {
        code: "DPD".to_string(),
        name: "DPD Road".to_string(),
        currency,
        supported: vec![CarrierServiceLevel::Economy, CarrierServiceLevel::Standard, CarrierServiceLevel::Express],
        zones,
        rates,
        fuel_bps: 1100,
        oversize_threshold_cm: 120,
        oversize_surcharge_minor: 1900,
        remote_surcharge_minor: 850,
        fragile_surcharge_minor: 500,
        volumetric_divisor: 6000,
        transit_days,
    })
}

/// Returns the default carrier set for the shipping service.
pub fn default_carriers() -> DomainResult<Vec<Box<dyn Carrier>>> {
    Ok(vec![
        Box::new(dhl_europe()?),
        Box::new(ups_worldwide()?),
        Box::new(dpd_road()?),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::CountryCode;
    use crate::parcel::{DimensionsCm, Parcel, WeightKg};
    use depot_core::Timestamp;

    fn req(service: CarrierServiceLevel, dest: CountryCode) -> QuoteRequest {
        let parcel = Parcel::new(DimensionsCm::new(30, 20, 10).unwrap(), WeightKg::from_grams(1500).unwrap()).unwrap();
        QuoteRequest::new(CountryCode::DE, dest, parcel, service, Timestamp::from_millis(0), "10115")
    }

    #[test]
    fn dhl_quotes_domestic_standard() {
        let carrier = dhl_europe().unwrap();
        let quote = carrier.quote(&req(CarrierServiceLevel::Standard, CountryCode::DE)).unwrap();
        assert_eq!(quote.carrier_code, "DHL");
        assert!(quote.total_charge.minor > quote.base_charge.minor);
    }

    #[test]
    fn ups_supports_overnight() {
        let carrier = ups_worldwide().unwrap();
        assert!(carrier.supports_service(CarrierServiceLevel::Overnight));
        let quote = carrier.quote(&req(CarrierServiceLevel::Overnight, CountryCode::DE)).unwrap();
        assert_eq!(quote.service, CarrierServiceLevel::Overnight);
    }

    #[test]
    fn unsupported_service_rejected() {
        let carrier = dhl_europe().unwrap();
        let err = carrier.quote(&req(CarrierServiceLevel::Overnight, CountryCode::DE)).unwrap_err();
        assert_eq!(err.code(), "invalid");
    }
}
