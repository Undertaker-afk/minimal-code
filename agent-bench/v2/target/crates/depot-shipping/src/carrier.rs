//! Carrier trait, quote model, and surcharge definitions.
//!
//! Carrier implementations provide deterministic rating for a
//! [`QuoteRequest`]. Surcharges are modeled explicitly so rate shopping can
//! explain totals.

use crate::address::CountryCode;
use crate::parcel::Parcel;
use crate::zone::Zone;
use depot_core::{DomainResult, Money, Timestamp};
use std::fmt;

/// Service level offered by a carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CarrierServiceLevel {
    /// Lowest-cost ground/economy service.
    Economy,
    /// Standard road service.
    Standard,
    /// Expedited service.
    Express,
    /// Next-business-day or fastest available service.
    Overnight,
}

impl CarrierServiceLevel {
    /// Stable code for APIs and labels.
    pub fn code(self) -> &'static str {
        match self {
            CarrierServiceLevel::Economy => "ECONOMY",
            CarrierServiceLevel::Standard => "STANDARD",
            CarrierServiceLevel::Express => "EXPRESS",
            CarrierServiceLevel::Overnight => "OVERNIGHT",
        }
    }

    /// Human-readable name.
    pub fn name(self) -> &'static str {
        match self {
            CarrierServiceLevel::Economy => "Economy",
            CarrierServiceLevel::Standard => "Standard",
            CarrierServiceLevel::Express => "Express",
            CarrierServiceLevel::Overnight => "Overnight",
        }
    }

    /// Relative speed rank, higher is faster.
    pub fn speed_rank(self) -> u8 {
        match self {
            CarrierServiceLevel::Economy => 1,
            CarrierServiceLevel::Standard => 2,
            CarrierServiceLevel::Express => 3,
            CarrierServiceLevel::Overnight => 4,
        }
    }
}

impl fmt::Display for CarrierServiceLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Kind of quote surcharge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SurchargeKind {
    /// Fuel surcharge, usually a percentage of base.
    Fuel,
    /// Oversize/large-package surcharge.
    Oversize,
    /// Remote area delivery surcharge.
    RemoteArea,
    /// Fragile/handling surcharge.
    FragileHandling,
    /// Insurance surcharge based on declared value.
    Insurance,
}

impl SurchargeKind {
    /// Display label.
    pub fn label(self) -> &'static str {
        match self {
            SurchargeKind::Fuel => "fuel",
            SurchargeKind::Oversize => "oversize",
            SurchargeKind::RemoteArea => "remote_area",
            SurchargeKind::FragileHandling => "fragile_handling",
            SurchargeKind::Insurance => "insurance",
        }
    }
}

impl fmt::Display for SurchargeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A surcharge applied to a quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipmentSurcharge {
    /// Surcharge kind.
    pub kind: SurchargeKind,
    /// Amount.
    pub amount: Money,
    /// Explanation.
    pub reason: String,
}

impl ShipmentSurcharge {
    /// Creates a surcharge.
    pub fn new(kind: SurchargeKind, amount: Money, reason: impl Into<String>) -> Self {
        Self {
            kind,
            amount,
            reason: reason.into(),
        }
    }
}

/// Input for rating a shipment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteRequest {
    /// Origin country.
    pub origin: CountryCode,
    /// Destination country.
    pub destination: CountryCode,
    /// Parcel being quoted.
    pub parcel: Parcel,
    /// Requested service level.
    pub service: CarrierServiceLevel,
    /// Shipment timestamp used for calendar/fuel rules.
    pub shipped_at: Timestamp,
    /// Destination postal code, used for remote-area heuristics.
    pub destination_postal_code: String,
    /// Whether destination is considered remote by caller override.
    pub remote_area: bool,
}

impl QuoteRequest {
    /// Creates a quote request.
    pub fn new(
        origin: CountryCode,
        destination: CountryCode,
        parcel: Parcel,
        service: CarrierServiceLevel,
        shipped_at: Timestamp,
        destination_postal_code: impl Into<String>,
    ) -> Self {
        Self {
            origin,
            destination,
            parcel,
            service,
            shipped_at,
            destination_postal_code: destination_postal_code.into(),
            remote_area: false,
        }
    }

    /// Sets remote-area flag.
    pub fn with_remote_area(mut self, remote_area: bool) -> Self {
        self.remote_area = remote_area;
        self
    }
}

/// A carrier quote returned by rating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarrierQuote {
    /// Carrier code.
    pub carrier_code: String,
    /// Carrier display name.
    pub carrier_name: String,
    /// Service level.
    pub service: CarrierServiceLevel,
    /// Zone used for rating.
    pub zone: Zone,
    /// Base transportation charge before surcharges.
    pub base_charge: Money,
    /// Itemized surcharges.
    pub surcharges: Vec<ShipmentSurcharge>,
    /// Total charge including surcharges.
    pub total_charge: Money,
    /// Estimated transit in business days.
    pub transit_business_days: u32,
    /// Billable weight in grams.
    pub billable_weight_grams: u32,
}

impl CarrierQuote {
    /// Computes total from base + surcharges.
    pub fn compute_total(base: Money, surcharges: &[ShipmentSurcharge]) -> DomainResult<Money> {
        let mut total = base;
        for s in surcharges {
            total = total.checked_add(s.amount)?;
        }
        Ok(total)
    }

    /// Returns surcharge total.
    pub fn surcharge_total(&self) -> DomainResult<Money> {
        Money::sum(
            self.base_charge.currency,
            self.surcharges.iter().map(|s| s.amount),
        )
    }
}

/// Carrier rating interface.
///
/// Implementations must be deterministic for the same request and internal
/// table configuration.
pub trait Carrier: Send + Sync + fmt::Debug {
    /// Stable carrier code.
    fn code(&self) -> &str;
    /// Human display name.
    fn name(&self) -> &str;
    /// Supported service levels.
    fn supported_services(&self) -> &[CarrierServiceLevel];
    /// Returns a quote for the request.
    fn quote(&self, request: &QuoteRequest) -> DomainResult<CarrierQuote>;

    /// Returns true when service is supported.
    fn supports_service(&self, service: CarrierServiceLevel) -> bool {
        self.supported_services().contains(&service)
    }
}

/// Helper to build a fuel surcharge from a base charge and basis points.
pub fn fuel_surcharge(base: Money, fuel_bps: i64) -> ShipmentSurcharge {
    let amount = base.apply_bps(fuel_bps);
    ShipmentSurcharge::new(
        SurchargeKind::Fuel,
        amount,
        format!("fuel surcharge {fuel_bps} bps"),
    )
}

/// Helper to build an oversize surcharge when longest side exceeds threshold.
pub fn oversize_surcharge(
    currency: depot_core::Currency,
    amount_minor: i64,
    threshold_cm: u32,
    longest_cm: u32,
) -> Option<ShipmentSurcharge> {
    if longest_cm > threshold_cm {
        Some(ShipmentSurcharge::new(
            SurchargeKind::Oversize,
            Money::new(amount_minor, currency),
            format!("longest side {longest_cm}cm exceeds {threshold_cm}cm"),
        ))
    } else {
        None
    }
}

/// Helper to build a remote-area surcharge.
pub fn remote_area_surcharge(
    currency: depot_core::Currency,
    amount_minor: i64,
    remote: bool,
) -> Option<ShipmentSurcharge> {
    if remote {
        Some(ShipmentSurcharge::new(
            SurchargeKind::RemoteArea,
            Money::new(amount_minor, currency),
            "remote area delivery".to_string(),
        ))
    } else {
        None
    }
}

/// Helper to build a fragile handling surcharge.
pub fn fragile_surcharge(
    currency: depot_core::Currency,
    amount_minor: i64,
    fragile: bool,
) -> Option<ShipmentSurcharge> {
    if fragile {
        Some(ShipmentSurcharge::new(
            SurchargeKind::FragileHandling,
            Money::new(amount_minor, currency),
            "fragile handling".to_string(),
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Currency;

    #[test]
    fn fuel_surcharge_applies_bps() {
        let s = fuel_surcharge(Money::new(10_00, Currency::Eur), 1250);
        assert_eq!(s.amount, Money::new(1_25, Currency::Eur));
        assert_eq!(s.kind, SurchargeKind::Fuel);
    }

    #[test]
    fn quote_total_sums_surcharges() {
        let base = Money::new(10_00, Currency::Eur);
        let surcharges = vec![
            ShipmentSurcharge::new(SurchargeKind::Fuel, Money::new(1_00, Currency::Eur), "fuel"),
            ShipmentSurcharge::new(SurchargeKind::Oversize, Money::new(2_50, Currency::Eur), "oversize"),
        ];
        let total = CarrierQuote::compute_total(base, &surcharges).unwrap();
        assert_eq!(total, Money::new(13_50, Currency::Eur));
    }
}
