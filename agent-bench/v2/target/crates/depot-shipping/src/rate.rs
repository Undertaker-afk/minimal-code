//! Rate shopping across multiple carriers.
//!
//! [`RateShopper`] collects quotes from all configured carriers and selects
//! the best option according to [`ShoppingCriteria`].

use crate::carrier::{Carrier, CarrierQuote, CarrierServiceLevel, QuoteRequest};
use depot_core::{DomainError, DomainResult};

/// Criteria for selecting a quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShoppingCriteria {
    /// Lowest total charge; tie-break by faster transit, then carrier code.
    Cheapest,
    /// Fastest transit; tie-break by lower total, then carrier code.
    Fastest,
    /// Balanced score favoring lower cost and faster transit.
    ///
    /// Score = total_minor * 10 + transit_business_days * 2500. Lower is better.
    BestValue,
}

/// Outcome of a rate-shopping operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateSelection {
    /// Selected quote.
    pub selected: CarrierQuote,
    /// All successful quotes considered, sorted by the applied criteria.
    pub considered: Vec<CarrierQuote>,
    /// Carrier/service pairs that were skipped with errors.
    pub skipped: Vec<RateSkip>,
}

/// A quote that could not be produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateSkip {
    /// Carrier code.
    pub carrier_code: String,
    /// Requested service.
    pub service: CarrierServiceLevel,
    /// Error code.
    pub error_code: String,
    /// Error message.
    pub message: String,
}

/// Shops rates across carriers.
#[derive(Debug, Default)]
pub struct RateShopper {
    carriers: Vec<Box<dyn Carrier>>,
}

impl RateShopper {
    /// Creates an empty shopper.
    pub fn new() -> Self {
        Self { carriers: Vec::new() }
    }

    /// Adds a carrier.
    pub fn add_carrier(&mut self, carrier: Box<dyn Carrier>) {
        self.carriers.push(carrier);
    }

    /// Adds carriers from an iterator.
    pub fn extend<I: IntoIterator<Item = Box<dyn Carrier>>>(&mut self, carriers: I) {
        self.carriers.extend(carriers);
    }

    /// Number of configured carriers.
    pub fn carrier_count(&self) -> usize {
        self.carriers.len()
    }

    /// Returns quotes for all carriers that support the requested service.
    pub fn quote_all(&self, request: &QuoteRequest) -> DomainResult<Vec<CarrierQuote>> {
        if self.carriers.is_empty() {
            return Err(DomainError::invalid("carriers", "at least one carrier is required"));
        }
        let mut quotes = Vec::new();
        let mut errors = Vec::new();
        for carrier in &self.carriers {
            if !carrier.supports_service(request.service) {
                continue;
            }
            match carrier.quote(request) {
                Ok(q) => quotes.push(q),
                Err(e) => errors.push(format!("{}: {}", carrier.code(), e)),
            }
        }
        if quotes.is_empty() {
            if errors.is_empty() {
                return Err(DomainError::not_found(
                    "quote",
                    format!("no carrier supports service {}", request.service),
                ));
            }
            return Err(DomainError::invalid("quote", errors.join("; ")));
        }
        Ok(quotes)
    }

    /// Returns quotes and skipped failures for supported carriers.
    pub fn quote_all_with_skips(&self, request: &QuoteRequest) -> DomainResult<(Vec<CarrierQuote>, Vec<RateSkip>)> {
        if self.carriers.is_empty() {
            return Err(DomainError::invalid("carriers", "at least one carrier is required"));
        }
        let mut quotes = Vec::new();
        let mut skipped = Vec::new();
        for carrier in &self.carriers {
            if !carrier.supports_service(request.service) {
                skipped.push(RateSkip {
                    carrier_code: carrier.code().to_string(),
                    service: request.service,
                    error_code: "unsupported_service".to_string(),
                    message: format!("service {} not supported", request.service),
                });
                continue;
            }
            match carrier.quote(request) {
                Ok(q) => quotes.push(q),
                Err(e) => skipped.push(RateSkip {
                    carrier_code: carrier.code().to_string(),
                    service: request.service,
                    error_code: e.code().to_string(),
                    message: e.to_string(),
                }),
            }
        }
        if quotes.is_empty() {
            return Err(DomainError::not_found(
                "quote",
                format!("no quotes available for {}", request.service),
            ));
        }
        Ok((quotes, skipped))
    }

    /// Selects the best quote according to criteria.
    pub fn shop(&self, request: &QuoteRequest, criteria: ShoppingCriteria) -> DomainResult<RateSelection> {
        let (mut quotes, skipped) = self.quote_all_with_skips(request)?;
        sort_quotes(&mut quotes, criteria);
        let selected = quotes
            .first()
            .cloned()
            .ok_or_else(|| DomainError::not_found("quote", "no quotes available"))?;
        Ok(RateSelection {
            selected,
            considered: quotes,
            skipped,
        })
    }

    /// Shops across multiple service levels and returns best overall selection.
    pub fn shop_services(
        &self,
        base: &QuoteRequest,
        services: &[CarrierServiceLevel],
        criteria: ShoppingCriteria,
    ) -> DomainResult<RateSelection> {
        if services.is_empty() {
            return Err(DomainError::invalid("services", "must not be empty"));
        }
        let mut all_quotes = Vec::new();
        let mut all_skipped = Vec::new();
        for service in services {
            let mut req = base.clone();
            req.service = *service;
            match self.quote_all_with_skips(&req) {
                Ok((quotes, skipped)) => {
                    all_quotes.extend(quotes);
                    all_skipped.extend(skipped);
                }
                Err(e) => {
                    all_skipped.push(RateSkip {
                        carrier_code: "*".to_string(),
                        service: *service,
                        error_code: e.code().to_string(),
                        message: e.to_string(),
                    });
                }
            }
        }
        if all_quotes.is_empty() {
            return Err(DomainError::not_found("quote", "no quotes available for requested services"));
        }
        sort_quotes(&mut all_quotes, criteria);
        let selected = all_quotes.first().cloned().unwrap();
        Ok(RateSelection {
            selected,
            considered: all_quotes,
            skipped: all_skipped,
        })
    }
}

fn sort_quotes(quotes: &mut [CarrierQuote], criteria: ShoppingCriteria) {
    quotes.sort_by(|a, b| match criteria {
        ShoppingCriteria::Cheapest => a
            .total_charge
            .minor
            .cmp(&b.total_charge.minor)
            .then(a.transit_business_days.cmp(&b.transit_business_days))
            .then(a.carrier_code.cmp(&b.carrier_code)),
        ShoppingCriteria::Fastest => a
            .transit_business_days
            .cmp(&b.transit_business_days)
            .then(a.total_charge.minor.cmp(&b.total_charge.minor))
            .then(a.carrier_code.cmp(&b.carrier_code)),
        ShoppingCriteria::BestValue => best_value_score(a)
            .cmp(&best_value_score(b))
            .then(a.total_charge.minor.cmp(&b.total_charge.minor))
            .then(a.transit_business_days.cmp(&b.transit_business_days))
            .then(a.carrier_code.cmp(&b.carrier_code)),
    });
}

fn best_value_score(q: &CarrierQuote) -> i64 {
    q.total_charge.minor.saturating_mul(10) + (q.transit_business_days as i64).saturating_mul(2500)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::CountryCode;
    use crate::carriers::{dhl_europe, dpd_road, ups_worldwide};
    use crate::parcel::{DimensionsCm, Parcel, WeightKg};
    use depot_core::Timestamp;

    fn request(service: CarrierServiceLevel) -> QuoteRequest {
        let parcel = Parcel::new(DimensionsCm::new(30, 20, 10).unwrap(), WeightKg::from_grams(1200).unwrap()).unwrap();
        QuoteRequest::new(CountryCode::DE, CountryCode::DE, parcel, service, Timestamp::from_millis(0), "10115")
    }

    #[test]
    fn shops_cheapest() {
        let mut shopper = RateShopper::new();
        shopper.add_carrier(Box::new(dhl_europe().unwrap()));
        shopper.add_carrier(Box::new(ups_worldwide().unwrap()));
        shopper.add_carrier(Box::new(dpd_road().unwrap()));
        let sel = shopper.shop(&request(CarrierServiceLevel::Standard), ShoppingCriteria::Cheapest).unwrap();
        assert!(!sel.considered.is_empty());
        let min = sel.considered.iter().map(|q| q.total_charge.minor).min().unwrap();
        assert_eq!(sel.selected.total_charge.minor, min);
    }

    #[test]
    fn shops_fastest_across_services() {
        let mut shopper = RateShopper::new();
        shopper.add_carrier(Box::new(ups_worldwide().unwrap()));
        shopper.add_carrier(Box::new(dhl_europe().unwrap()));
        let sel = shopper
            .shop_services(
                &request(CarrierServiceLevel::Standard),
                &[CarrierServiceLevel::Standard, CarrierServiceLevel::Overnight],
                ShoppingCriteria::Fastest,
            )
            .unwrap();
        assert_eq!(sel.selected.transit_business_days, sel.considered.iter().map(|q| q.transit_business_days).min().unwrap());
    }
}
