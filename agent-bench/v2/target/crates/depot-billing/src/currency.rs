//! Currency conversion with an as-of FX rate table.
//!
//! Rates are stored as basis points relative to a quote convention:
//! `1 unit of base = rate_bps / 10_000 units of quote` is not precise enough
//! for money conversion, so rates are represented as `quote_minor_per_base_minor`
//! scaled by `1_000_000` (parts-per-million) to support common FX quotes while
//! keeping integer arithmetic. Conversion rounds half away from zero.

use depot_core::{Currency, DomainError, DomainResult, Money, Timestamp};
use std::collections::BTreeMap;

/// A single FX rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExchangeRate {
    /// Base currency.
    pub base: Currency,
    /// Quote currency.
    pub quote: Currency,
    /// Quote minor units per base minor unit, scaled by 1_000_000.
    /// Example: 1.10 USD/EUR => 1_100_000.
    pub quote_per_base_ppm: i64,
    /// Timestamp when the rate becomes effective.
    pub as_of: Timestamp,
    /// Optional source label.
    pub source: Option<String>,
}

impl ExchangeRate {
    /// Creates a validated FX rate.
    pub fn new(
        base: Currency,
        quote: Currency,
        quote_per_base_ppm: i64,
        as_of: Timestamp,
        source: Option<String>,
    ) -> DomainResult<Self> {
        if base == quote {
            return Err(DomainError::invalid(
                "currency",
                "base and quote currencies must differ; use identity conversion",
            ));
        }
        if quote_per_base_ppm <= 0 {
            return Err(DomainError::invalid(
                "quote_per_base_ppm",
                format!("rate must be positive, got {quote_per_base_ppm}"),
            ));
        }
        if let Some(src) = &source {
            if src.trim().is_empty() {
                return Err(DomainError::invalid(
                    "source",
                    "source must not be blank when present",
                ));
            }
        }
        Ok(Self {
            base,
            quote,
            quote_per_base_ppm,
            as_of,
            source,
        })
    }

    /// Converts a money amount using this rate.
    pub fn convert(&self, amount: Money) -> DomainResult<Money> {
        if amount.currency != self.base {
            return Err(DomainError::CurrencyMismatch {
                left: self.base.code().into(),
                right: amount.currency.code().into(),
            });
        }
        let raw = amount.minor as i128 * self.quote_per_base_ppm as i128;
        let converted = round_half_away(raw, 1_000_000);
        Ok(Money::new(converted, self.quote))
    }

    /// Returns the inverse rate.
    pub fn inverse(&self) -> DomainResult<ExchangeRate> {
        // inverse ppm = 1_000_000 / ppm scaled by 1_000_000 => 1_000_000_000_000 / ppm
        let inv = round_half_away(1_000_000_000_000i128, self.quote_per_base_ppm as i128);
        if inv <= 0 {
            return Err(DomainError::invalid("quote_per_base_ppm", "inverse rate underflow"));
        }
        ExchangeRate::new(self.quote, self.base, inv, self.as_of, self.source.clone())
    }
}

/// FX rate table with effective-date lookup.
#[derive(Debug, Clone, Default)]
pub struct FxRateTable {
    // key: (base, quote) -> rates sorted by as_of ascending
    rates: BTreeMap<(Currency, Currency), Vec<ExchangeRate>>,
}

impl FxRateTable {
    /// Creates an empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a rate. Rates for the same pair and timestamp are replaced.
    pub fn insert(&mut self, rate: ExchangeRate) -> DomainResult<()> {
        let key = (rate.base, rate.quote);
        let entry = self.rates.entry(key).or_default();
        if let Some(existing) = entry.iter_mut().find(|r| r.as_of == rate.as_of) {
            *existing = rate;
            return Ok(());
        }
        entry.push(rate);
        entry.sort_by_key(|r| r.as_of.0);
        Ok(())
    }

    /// Inserts both direct and inverse rates.
    pub fn insert_bidirectional(&mut self, rate: ExchangeRate) -> DomainResult<()> {
        let inverse = rate.inverse()?;
        self.insert(rate)?;
        self.insert(inverse)?;
        Ok(())
    }

    /// Finds the latest rate at or before `as_of`.
    pub fn rate_at(&self, base: Currency, quote: Currency, as_of: Timestamp) -> Option<&ExchangeRate> {
        if base == quote {
            return None;
        }
        let rates = self.rates.get(&(base, quote))?;
        // latest rate with r.as_of <= as_of
        let idx = rates.partition_point(|r| r.as_of.0 <= as_of.0);
        if idx == 0 {
            None
        } else {
            rates.get(idx - 1)
        }
    }

    /// Converts money at an as-of timestamp.
    ///
    /// Same-currency conversion is identity. Missing rates return `NotFound`.
    pub fn convert(&self, amount: Money, quote: Currency, as_of: Timestamp) -> DomainResult<Money> {
        if amount.currency == quote {
            return Ok(Money::new(amount.minor, quote));
        }
        let rate = self.rate_at(amount.currency, quote, as_of).ok_or_else(|| {
            DomainError::not_found(
                "fx_rate",
                format!(
                    "{}->{}@{}",
                    amount.currency.code(),
                    quote.code(),
                    as_of.0
                ),
            )
        })?;
        rate.convert(amount)
    }

    /// Returns all rates for a pair.
    pub fn rates_for_pair(&self, base: Currency, quote: Currency) -> &[ExchangeRate] {
        self.rates
            .get(&(base, quote))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Number of stored directional rates.
    pub fn len(&self) -> usize {
        self.rates.values().map(Vec::len).sum()
    }

    /// Returns true when no rates are stored.
    pub fn is_empty(&self) -> bool {
        self.rates.is_empty()
    }
}

fn round_half_away(value: i128, denom: i128) -> i64 {
    debug_assert!(denom > 0);
    let q = value / denom;
    let r = value % denom;
    let adj = if r.abs() * 2 >= denom { value.signum() } else { 0 };
    (q + adj) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_with_direct_rate() {
        let mut t = FxRateTable::new();
        let r = ExchangeRate::new(
            Currency::Eur,
            Currency::Usd,
            1_100_000,
            Timestamp::from_millis(100),
            Some("test".into()),
        )
        .unwrap();
        t.insert(r).unwrap();
        let usd = t
            .convert(Money::eur(10_000), Currency::Usd, Timestamp::from_millis(200))
            .unwrap();
        assert_eq!(usd, Money::new(11_000, Currency::Usd));
    }

    #[test]
    fn as_of_selects_latest_effective() {
        let mut t = FxRateTable::new();
        t.insert(ExchangeRate::new(Currency::Eur, Currency::Usd, 1_100_000, Timestamp::from_millis(100), None).unwrap())
            .unwrap();
        t.insert(ExchangeRate::new(Currency::Eur, Currency::Usd, 1_200_000, Timestamp::from_millis(200), None).unwrap())
            .unwrap();
        let before = t.convert(Money::eur(10_000), Currency::Usd, Timestamp::from_millis(150)).unwrap();
        let after = t.convert(Money::eur(10_000), Currency::Usd, Timestamp::from_millis(250)).unwrap();
        assert_eq!(before.minor, 11_000);
        assert_eq!(after.minor, 12_000);
    }

    #[test]
    fn same_currency_identity() {
        let t = FxRateTable::new();
        let out = t.convert(Money::eur(500), Currency::Eur, Timestamp::from_millis(0)).unwrap();
        assert_eq!(out, Money::eur(500));
    }
}
