//! Sales KPI aggregation.
//!
//! The sales module computes operational KPIs from plain input records. It does not
//! depend on order or invoice crate types; callers map their domain objects into
//! [`SalesInput`] values. All monetary aggregates use [`Money`].

use crate::buckets::{Bucket, BucketGranularity, BucketRange, BucketSeries};
use depot_core::{Currency, DomainError, DomainResult, Money, Timestamp};
use std::collections::BTreeMap;

/// One sales observation used for KPI aggregation.
///
/// A record usually represents one order, checkout, or invoice snapshot. The caller
/// decides how to map domain events; the aggregator only enforces accounting rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesInput {
    /// Event timestamp used for bucketing.
    pub timestamp: Timestamp,
    /// Gross revenue contribution for the record.
    pub revenue: Money,
    /// Number of units sold.
    pub units: i64,
    /// Whether the record represents a converted checkout/order.
    pub converted: bool,
    /// Whether the record represents a return/refund event.
    pub returned: bool,
    /// Number of checkout opportunities represented by this record.
    ///
    /// For order-level feeds this is commonly 1 for a converted order and 0 for
    /// non-checkout records; for session-level feeds it can represent sessions.
    pub opportunities: u32,
}

impl SalesInput {
    /// Creates a converted sale record.
    pub fn sale(timestamp: Timestamp, revenue: Money, units: i64) -> Self {
        Self {
            timestamp,
            revenue,
            units,
            converted: true,
            returned: false,
            opportunities: 1,
        }
    }

    /// Creates a non-converted opportunity (e.g. abandoned checkout/session).
    pub fn opportunity(timestamp: Timestamp, currency: Currency) -> Self {
        Self {
            timestamp,
            revenue: Money::zero(currency),
            units: 0,
            converted: false,
            returned: false,
            opportunities: 1,
        }
    }

    /// Marks this record as returned/refunded.
    pub fn with_returned(mut self, returned: bool) -> Self {
        self.returned = returned;
        self
    }

    /// Sets opportunity count.
    pub fn with_opportunities(mut self, opportunities: u32) -> Self {
        self.opportunities = opportunities;
        self
    }

    /// Validates basic invariants.
    pub fn validate(&self) -> DomainResult<()> {
        if self.units < 0 {
            return Err(DomainError::invalid(
                "sales.units",
                format!("units must be >= 0, got {}", self.units),
            ));
        }
        if self.returned && !self.converted {
            return Err(DomainError::invalid(
                "sales.returned",
                "a non-converted record cannot be marked returned",
            ));
        }
        Ok(())
    }
}

/// Aggregated KPIs for one bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesBucketKpi {
    /// Bucket key.
    pub bucket: Bucket,
    /// Currency of monetary fields.
    pub currency: Currency,
    /// Sum of revenue for converted records.
    pub revenue: Money,
    /// Number of converted records/orders.
    pub orders: u64,
    /// Total units sold in converted records.
    pub units: u64,
    /// Converted records count.
    pub conversions: u64,
    /// Opportunity count used as conversion denominator.
    pub opportunities: u64,
    /// Returned converted records.
    pub returns: u64,
}

impl SalesBucketKpi {
    /// Creates an empty KPI row for a bucket.
    pub fn empty(bucket: Bucket, currency: Currency) -> Self {
        Self {
            bucket,
            currency,
            revenue: Money::zero(currency),
            orders: 0,
            units: 0,
            conversions: 0,
            opportunities: 0,
            returns: 0,
        }
    }

    /// Average order value (revenue / orders).
    ///
    /// Returns zero money when there are no orders.
    pub fn average_order_value(&self) -> Money {
        if self.orders == 0 {
            Money::zero(self.currency)
        } else {
            Money::new(self.revenue.minor / self.orders as i64, self.currency)
        }
    }

    /// Alias for AOV used by report callers.
    pub fn aov(&self) -> Money {
        self.average_order_value()
    }

    /// Conversion rate in basis points (`conversions / opportunities * 10_000`).
    pub fn conversion_rate_bps(&self) -> u32 {
        ratio_bps(self.conversions, self.opportunities)
    }

    /// Return rate in basis points (`returns / orders * 10_000`).
    pub fn return_rate_bps(&self) -> u32 {
        ratio_bps(self.returns, self.orders)
    }

    /// Conversion rate as percentage (`0.0..=100.0+` in malformed data, normally bounded).
    pub fn conversion_rate_pct(&self) -> f64 {
        ratio_pct(self.conversions, self.opportunities)
    }

    /// Return rate as percentage.
    pub fn return_rate_pct(&self) -> f64 {
        ratio_pct(self.returns, self.orders)
    }

    /// Units per order.
    pub fn units_per_order(&self) -> f64 {
        if self.orders == 0 {
            0.0
        } else {
            self.units as f64 / self.orders as f64
        }
    }

    fn absorb(&mut self, input: &SalesInput) -> DomainResult<()> {
        input.validate()?;
        if input.revenue.currency != self.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: input.revenue.currency.code().into(),
            });
        }
        self.opportunities = self.opportunities.saturating_add(input.opportunities as u64);
        if input.converted {
            self.revenue = self.revenue.checked_add(input.revenue)?;
            self.orders = self.orders.saturating_add(1);
            self.units = self.units.saturating_add(input.units as u64);
            self.conversions = self.conversions.saturating_add(1);
            if input.returned {
                self.returns = self.returns.saturating_add(1);
            }
        }
        Ok(())
    }
}

/// Full KPI report over a bucket range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesKpiReport {
    /// Granularity used for aggregation.
    pub granularity: BucketGranularity,
    /// Currency of monetary fields.
    pub currency: Currency,
    /// Per-bucket KPI rows in chronological order.
    pub buckets: Vec<SalesBucketKpi>,
}

impl SalesKpiReport {
    /// Returns aggregate totals across all buckets.
    pub fn totals(&self) -> DomainResult<SalesBucketKpi> {
        let bucket = self
            .buckets
            .first()
            .map(|b| b.bucket)
            .unwrap_or(Bucket::Day { day_index: 0 });
        let mut total = SalesBucketKpi::empty(bucket, self.currency);
        // Preserve a synthetic "total" bucket key while summing metrics.
        for row in &self.buckets {
            if row.currency != self.currency {
                return Err(DomainError::CurrencyMismatch {
                    left: self.currency.code().into(),
                    right: row.currency.code().into(),
                });
            }
            total.revenue = total.revenue.checked_add(row.revenue)?;
            total.orders = total.orders.saturating_add(row.orders);
            total.units = total.units.saturating_add(row.units);
            total.conversions = total.conversions.saturating_add(row.conversions);
            total.opportunities = total.opportunities.saturating_add(row.opportunities);
            total.returns = total.returns.saturating_add(row.returns);
        }
        Ok(total)
    }

    /// Returns the bucket with the highest revenue, if any.
    pub fn top_revenue_bucket(&self) -> Option<&SalesBucketKpi> {
        self.buckets.iter().max_by_key(|b| b.revenue.minor)
    }

    /// Returns the bucket with the highest AOV among buckets with orders.
    pub fn top_aov_bucket(&self) -> Option<&SalesBucketKpi> {
        self.buckets
            .iter()
            .filter(|b| b.orders > 0)
            .max_by_key(|b| b.aov().minor)
    }

    /// Returns average revenue per bucket.
    pub fn average_bucket_revenue(&self) -> Money {
        if self.buckets.is_empty() {
            return Money::zero(self.currency);
        }
        let sum = self
            .buckets
            .iter()
            .fold(0i64, |acc, b| acc.saturating_add(b.revenue.minor));
        Money::new(sum / self.buckets.len() as i64, self.currency)
    }
}

/// Aggregates sales inputs into bucket KPIs.
///
/// The report covers `range` and fills missing buckets with zeroed KPIs. Inputs
/// outside the range are ignored.
pub fn aggregate_sales(
    inputs: &[SalesInput],
    granularity: BucketGranularity,
    range: BucketRange,
    currency: Currency,
) -> DomainResult<SalesKpiReport> {
    if range.start.granularity() != granularity {
        return Err(DomainError::invalid(
            "sales_range",
            format!(
                "range granularity {} does not match {}",
                range.start.granularity(),
                granularity
            ),
        ));
    }

    let mut series: BucketSeries<SalesBucketKpi> = BucketSeries::new(granularity);
    for bucket in range.buckets() {
        series.insert(bucket, SalesBucketKpi::empty(bucket, currency))?;
    }

    for input in inputs {
        input.validate()?;
        let bucket = Bucket::for_timestamp(input.timestamp, granularity);
        if bucket < range.start || bucket > range.end {
            continue;
        }
        if input.revenue.currency != currency {
            return Err(DomainError::CurrencyMismatch {
                left: currency.code().into(),
                right: input.revenue.currency.code().into(),
            });
        }
        let row = series.get_mut(&bucket).ok_or_else(|| {
            DomainError::invalid("sales_bucket", format!("missing bucket {}", bucket.key()))
        })?;
        row.absorb(input)?;
    }

    let buckets = series.into_entries().into_iter().map(|(_, v)| v).collect();
    Ok(SalesKpiReport {
        granularity,
        currency,
        buckets,
    })
}

/// Aggregates sales inputs using the min/max input timestamp as the auto range.
///
/// Returns an empty report when there are no inputs.
pub fn aggregate_sales_auto(
    inputs: &[SalesInput],
    granularity: BucketGranularity,
    currency: Currency,
) -> DomainResult<SalesKpiReport> {
    if inputs.is_empty() {
        return Ok(SalesKpiReport {
            granularity,
            currency,
            buckets: Vec::new(),
        });
    }
    let mut min_ts = inputs[0].timestamp;
    let mut max_ts = inputs[0].timestamp;
    for input in inputs {
        input.validate()?;
        if input.revenue.currency != currency {
            return Err(DomainError::CurrencyMismatch {
                left: currency.code().into(),
                right: input.revenue.currency.code().into(),
            });
        }
        if input.timestamp < min_ts {
            min_ts = input.timestamp;
        }
        if input.timestamp > max_ts {
            max_ts = input.timestamp;
        }
    }
    let range = BucketRange::covering(min_ts, max_ts, granularity)?;
    aggregate_sales(inputs, granularity, range, currency)
}

/// Groups KPI rows by a higher-level key derived from each row.
///
/// The callback receives a reference to a bucket KPI and returns a grouping key.
pub fn group_kpis_by<K, F>(report: &SalesKpiReport, mut key_fn: F) -> BTreeMap<K, Vec<SalesBucketKpi>>
where
    K: Ord,
    F: FnMut(&SalesBucketKpi) -> K,
{
    let mut out: BTreeMap<K, Vec<SalesBucketKpi>> = BTreeMap::new();
    for row in &report.buckets {
        out.entry(key_fn(row)).or_default().push(row.clone());
    }
    out
}

/// Sums KPI rows into one row with the given bucket label.
///
/// The `bucket` argument is used as the output row bucket; it is typically a
/// synthetic period label chosen by the caller.
pub fn sum_kpi_rows(
    bucket: Bucket,
    currency: Currency,
    rows: &[SalesBucketKpi],
) -> DomainResult<SalesBucketKpi> {
    let mut total = SalesBucketKpi::empty(bucket, currency);
    for row in rows {
        if row.currency != currency {
            return Err(DomainError::CurrencyMismatch {
                left: currency.code().into(),
                right: row.currency.code().into(),
            });
        }
        total.revenue = total.revenue.checked_add(row.revenue)?;
        total.orders = total.orders.saturating_add(row.orders);
        total.units = total.units.saturating_add(row.units);
        total.conversions = total.conversions.saturating_add(row.conversions);
        total.opportunities = total.opportunities.saturating_add(row.opportunities);
        total.returns = total.returns.saturating_add(row.returns);
    }
    Ok(total)
}

fn ratio_bps(numerator: u64, denominator: u64) -> u32 {
    if denominator == 0 {
        0
    } else {
        let bps = numerator.saturating_mul(10_000) / denominator;
        bps.min(u32::MAX as u64) as u32
    }
}

fn ratio_pct(numerator: u64, denominator: u64) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        (numerator as f64 / denominator as f64) * 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buckets::BucketGranularity;

    fn ts(day: i64) -> Timestamp {
        Timestamp::from_millis(day * 86_400_000)
    }

    #[test]
    fn aggregates_sales_and_fills_gaps() {
        let inputs = vec![
            SalesInput::sale(ts(0), Money::eur(1000), 2),
            SalesInput::sale(ts(2), Money::eur(500), 1).with_returned(true),
            SalesInput::opportunity(ts(1), Currency::Eur),
        ];
        let range = BucketRange::new(Bucket::Day { day_index: 0 }, Bucket::Day { day_index: 2 })
            .unwrap();
        let report = aggregate_sales(&inputs, BucketGranularity::Day, range, Currency::Eur)
            .unwrap();
        assert_eq!(report.buckets.len(), 3);
        assert_eq!(report.buckets[0].revenue, Money::eur(1000));
        assert_eq!(report.buckets[1].orders, 0);
        assert_eq!(report.buckets[1].opportunities, 1);
        assert_eq!(report.buckets[2].returns, 1);
        let totals = report.totals().unwrap();
        assert_eq!(totals.revenue, Money::eur(1500));
        assert_eq!(totals.orders, 2);
        assert_eq!(totals.units, 3);
    }

    #[test]
    fn rejects_currency_mismatch() {
        let inputs = vec![SalesInput::sale(ts(0), Money::new(100, Currency::Usd), 1)];
        let range = BucketRange::new(Bucket::Day { day_index: 0 }, Bucket::Day { day_index: 0 })
            .unwrap();
        let err = aggregate_sales(&inputs, BucketGranularity::Day, range, Currency::Eur)
            .unwrap_err();
        assert_eq!(err.code(), "currency_mismatch");
    }
}
