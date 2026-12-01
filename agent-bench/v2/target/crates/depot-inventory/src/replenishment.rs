//! Replenishment planning: reorder point, safety stock, and EOQ-style suggestions.
//!
//! Uses a [`DemandHistory`] of observed demand samples to compute average daily
//! demand and demand variability, then produces [`EoqRecommendation`]s for SKUs
//! that fall below their reorder point.

use depot_core::{DomainError, DomainResult, Sku};
use std::collections::BTreeMap;
use std::fmt;

/// A single observed demand sample (units demanded over a period).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandSample {
    /// Day index or period identifier (monotonic).
    pub period: i64,
    /// Units demanded in the period.
    pub qty: i64,
}

impl DemandSample {
    /// Creates a new demand sample. `qty` must be non-negative.
    pub fn new(period: i64, qty: i64) -> DomainResult<Self> {
        if qty < 0 {
            return Err(DomainError::invalid("qty", "must be non-negative"));
        }
        Ok(Self { period, qty })
    }
}

/// Demand history for a SKU.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DemandHistory {
    samples: Vec<DemandSample>,
}

impl DemandHistory {
    /// Creates an empty demand history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a sample.
    pub fn push(&mut self, sample: DemandSample) {
        self.samples.push(sample);
    }

    /// Adds a sample from raw values.
    pub fn record(&mut self, period: i64, qty: i64) -> DomainResult<()> {
        self.push(DemandSample::new(period, qty)?);
        Ok(())
    }

    /// Returns the samples.
    pub fn samples(&self) -> &[DemandSample] {
        &self.samples
    }

    /// Number of samples.
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Returns true if empty.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Average daily/period demand. Returns 0.0 if no samples.
    pub fn average_daily_demand(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let total: i64 = self.samples.iter().map(|s| s.qty).sum();
        total as f64 / self.samples.len() as f64
    }

    /// Sample standard deviation of demand. Returns 0.0 if < 2 samples.
    pub fn demand_stddev(&self) -> f64 {
        let n = self.samples.len();
        if n < 2 {
            return 0.0;
        }
        let mean = self.average_daily_demand();
        let variance = self
            .samples
            .iter()
            .map(|s| {
                let d = s.qty as f64 - mean;
                d * d
            })
            .sum::<f64>()
            / ((n - 1) as f64);
        variance.sqrt()
    }

    /// Maximum observed demand in a single period.
    pub fn max_demand(&self) -> i64 {
        self.samples.iter().map(|s| s.qty).max().unwrap_or(0)
    }

    /// Total demand across all samples.
    pub fn total_demand(&self) -> i64 {
        self.samples.iter().map(|s| s.qty).sum()
    }
}

/// Policy parameters for reorder point / safety stock calculation.
#[derive(Debug, Clone, PartialEq)]
pub struct ReorderPolicy {
    /// Lead time in days (periods).
    pub lead_time_days: f64,
    /// Service factor (z-score) for safety stock, e.g. 1.65 for ~95%.
    pub service_factor: f64,
    /// Minimum order quantity.
    pub min_order_qty: i64,
    /// Order multiple / lot size rounding (1 = no rounding).
    pub order_multiple: i64,
}

impl ReorderPolicy {
    /// Creates a new reorder policy with validation.
    pub fn new(
        lead_time_days: f64,
        service_factor: f64,
        min_order_qty: i64,
        order_multiple: i64,
    ) -> DomainResult<Self> {
        if !lead_time_days.is_finite() || lead_time_days < 0.0 {
            return Err(DomainError::invalid(
                "lead_time_days",
                "must be finite and non-negative",
            ));
        }
        if !service_factor.is_finite() || service_factor < 0.0 {
            return Err(DomainError::invalid(
                "service_factor",
                "must be finite and non-negative",
            ));
        }
        if min_order_qty < 0 {
            return Err(DomainError::invalid(
                "min_order_qty",
                "must be non-negative",
            ));
        }
        if order_multiple <= 0 {
            return Err(DomainError::invalid("order_multiple", "must be positive"));
        }
        Ok(Self {
            lead_time_days,
            service_factor,
            min_order_qty,
            order_multiple,
        })
    }

    /// Computes safety stock given demand standard deviation.
    /// safety_stock = service_factor * stddev * sqrt(lead_time_days)
    pub fn safety_stock(&self, demand_stddev: f64) -> i64 {
        let lt = self.lead_time_days.max(0.0);
        let ss = self.service_factor * demand_stddev * lt.sqrt();
        if ss.is_finite() && ss > 0.0 {
            ss.ceil() as i64
        } else {
            0
        }
    }

    /// Computes reorder point: avg_daily_demand * lead_time + safety_stock.
    pub fn reorder_point(&self, avg_daily_demand: f64, demand_stddev: f64) -> i64 {
        let lt_demand = avg_daily_demand * self.lead_time_days.max(0.0);
        let ss = self.safety_stock(demand_stddev) as f64;
        let rop = lt_demand + ss;
        if rop.is_finite() && rop > 0.0 {
            rop.ceil() as i64
        } else {
            0
        }
    }

    /// Rounds an order quantity up to min_order_qty and order_multiple.
    pub fn round_order_qty(&self, raw_qty: i64) -> i64 {
        let mut qty = raw_qty.max(0);
        if qty == 0 {
            return 0;
        }
        if qty < self.min_order_qty {
            qty = self.min_order_qty;
        }
        let m = self.order_multiple.max(1);
        if qty % m != 0 {
            qty = ((qty / m) + 1) * m;
        }
        qty
    }
}

impl Default for ReorderPolicy {
    fn default() -> Self {
        Self {
            lead_time_days: 7.0,
            service_factor: 1.65,
            min_order_qty: 1,
            order_multiple: 1,
        }
    }
}

/// Input parameters for EOQ calculation.
#[derive(Debug, Clone, PartialEq)]
pub struct EoqInput {
    /// Annual/period demand in units (must be > 0 for EOQ).
    pub annual_demand: f64,
    /// Ordering cost per order.
    pub ordering_cost: f64,
    /// Holding cost per unit per year/period.
    pub holding_cost_per_unit: f64,
}

impl EoqInput {
    /// Creates and validates EOQ input.
    pub fn new(annual_demand: f64, ordering_cost: f64, holding_cost_per_unit: f64) -> DomainResult<Self> {
        if !annual_demand.is_finite() || annual_demand <= 0.0 {
            return Err(DomainError::invalid(
                "annual_demand",
                "must be finite and > 0",
            ));
        }
        if !ordering_cost.is_finite() || ordering_cost < 0.0 {
            return Err(DomainError::invalid(
                "ordering_cost",
                "must be finite and non-negative",
            ));
        }
        if !holding_cost_per_unit.is_finite() || holding_cost_per_unit <= 0.0 {
            return Err(DomainError::invalid(
                "holding_cost_per_unit",
                "must be finite and > 0",
            ));
        }
        Ok(Self {
            annual_demand,
            ordering_cost,
            holding_cost_per_unit,
        })
    }

    /// Computes EOQ: sqrt(2 * D * S / H).
    pub fn eoq(&self) -> f64 {
        let numerator = 2.0 * self.annual_demand * self.ordering_cost;
        let eoq = (numerator / self.holding_cost_per_unit).sqrt();
        if eoq.is_finite() && eoq > 0.0 {
            eoq
        } else {
            0.0
        }
    }
}

/// Recommendation produced by the replenishment planner.
#[derive(Debug, Clone, PartialEq)]
pub struct EoqRecommendation {
    /// SKU being recommended.
    pub sku: Sku,
    /// Current available quantity.
    pub available: i64,
    /// Computed reorder point.
    pub reorder_point: i64,
    /// Computed safety stock.
    pub safety_stock: i64,
    /// Average daily demand.
    pub avg_daily_demand: f64,
    /// Demand standard deviation.
    pub demand_stddev: f64,
    /// EOQ quantity (raw), if EOQ inputs were provided.
    pub eoq_qty: Option<f64>,
    /// Recommended order quantity (rounded by policy).
    pub recommended_order_qty: i64,
    /// Whether replenishment is needed (available <= reorder_point).
    pub should_reorder: bool,
}

impl fmt::Display for EoqRecommendation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Replenish[sku={} avail={} rop={} ss={} rec={} reorder={}]",
            self.sku,
            self.available,
            self.reorder_point,
            self.safety_stock,
            self.recommended_order_qty,
            self.should_reorder
        )
    }
}

/// Planner that computes replenishment recommendations from demand histories.
#[derive(Debug, Clone, Default)]
pub struct ReplenishmentPlanner {
    /// Per-SKU demand histories.
    histories: BTreeMap<String, DemandHistory>,
    /// Default policy applied when no per-SKU policy exists.
    default_policy: ReorderPolicy,
    /// Per-SKU policy overrides.
    policies: BTreeMap<String, ReorderPolicy>,
    /// Per-SKU EOQ inputs.
    eoq_inputs: BTreeMap<String, EoqInput>,
}

impl ReplenishmentPlanner {
    /// Creates a new planner with default policy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a planner with a specific default policy.
    pub fn with_default_policy(policy: ReorderPolicy) -> Self {
        Self {
            default_policy: policy,
            ..Self::default()
        }
    }

    /// Sets the default policy.
    pub fn set_default_policy(&mut self, policy: ReorderPolicy) {
        self.default_policy = policy;
    }

    /// Returns the default policy.
    pub fn default_policy(&self) -> &ReorderPolicy {
        &self.default_policy
    }

    /// Sets a per-SKU policy override.
    pub fn set_policy(&mut self, sku: &Sku, policy: ReorderPolicy) {
        self.policies.insert(sku.as_str().to_owned(), policy);
    }

    /// Gets the effective policy for a SKU.
    pub fn policy_for(&self, sku: &Sku) -> &ReorderPolicy {
        self.policies
            .get(sku.as_str())
            .unwrap_or(&self.default_policy)
    }

    /// Sets EOQ input for a SKU.
    pub fn set_eoq_input(&mut self, sku: &Sku, input: EoqInput) {
        self.eoq_inputs.insert(sku.as_str().to_owned(), input);
    }

    /// Records a demand sample for a SKU.
    pub fn record_demand(&mut self, sku: &Sku, period: i64, qty: i64) -> DomainResult<()> {
        let sample = DemandSample::new(period, qty)?;
        self.histories
            .entry(sku.as_str().to_owned())
            .or_default()
            .push(sample);
        Ok(())
    }

    /// Returns the demand history for a SKU.
    pub fn history(&self, sku: &Sku) -> Option<&DemandHistory> {
        self.histories.get(sku.as_str())
    }

    /// Computes a recommendation for a SKU given its current available quantity.
    /// If no history exists, returns a recommendation with zeros and no reorder.
    pub fn recommend(&self, sku: &Sku, available: i64) -> DomainResult<EoqRecommendation> {
        if available < 0 {
            return Err(DomainError::invalid("available", "must be non-negative"));
        }
        let policy = self.policy_for(sku);
        let history = self.histories.get(sku.as_str());
        let (avg, stddev) = match history {
            Some(h) => (h.average_daily_demand(), h.demand_stddev()),
            None => (0.0, 0.0),
        };
        let safety_stock = policy.safety_stock(stddev);
        let reorder_point = policy.reorder_point(avg, stddev);
        let eoq_qty = self.eoq_inputs.get(sku.as_str()).map(|i| i.eoq());
        let should_reorder = available <= reorder_point && reorder_point > 0;

        let raw_order = if should_reorder {
            // Target: cover reorder point + one EOQ cycle, or at least rop - available
            let base = if let Some(eoq) = eoq_qty {
                let target = reorder_point as f64 + eoq;
                (target - available as f64).ceil() as i64
            } else {
                // Without EOQ, order enough to reach 2x reorder point as a simple heuristic
                let target = (reorder_point as i64).saturating_mul(2);
                target.saturating_sub(available)
            };
            base.max(reorder_point.saturating_sub(available))
        } else {
            0
        };
        let recommended_order_qty = policy.round_order_qty(raw_order);

        Ok(EoqRecommendation {
            sku: sku.clone(),
            available,
            reorder_point,
            safety_stock,
            avg_daily_demand: avg,
            demand_stddev: stddev,
            eoq_qty,
            recommended_order_qty,
            should_reorder,
        })
    }

    /// Returns recommendations for all SKUs with history or policy overrides.
    /// `available_by_sku` supplies current available quantities.
    pub fn recommend_all(
        &self,
        available_by_sku: &BTreeMap<String, i64>,
    ) -> DomainResult<Vec<EoqRecommendation>> {
        let mut skus: BTreeMap<String, ()> = BTreeMap::new();
        for k in self.histories.keys() {
            skus.insert(k.clone(), ());
        }
        for k in self.policies.keys() {
            skus.insert(k.clone(), ());
        }
        for k in available_by_sku.keys() {
            skus.insert(k.clone(), ());
        }
        let mut out = Vec::new();
        for sku_str in skus.keys() {
            let sku = Sku::new(sku_str);
            let available = available_by_sku.get(sku_str).copied().unwrap_or(0);
            out.push(self.recommend(&sku, available)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }

    #[test]
    fn demand_history_stats() {
        let mut h = DemandHistory::new();
        h.record(1, 10).unwrap();
        h.record(2, 20).unwrap();
        h.record(3, 30).unwrap();
        assert_eq!(h.len(), 3);
        assert!((h.average_daily_demand() - 20.0).abs() < 1e-9);
        assert!(h.demand_stddev() > 0.0);
        assert_eq!(h.max_demand(), 30);
        assert_eq!(h.total_demand(), 60);
    }

    #[test]
    fn reorder_policy_computes_rop_and_ss() {
        let p = ReorderPolicy::new(7.0, 1.65, 10, 5).unwrap();
        let ss = p.safety_stock(5.0);
        assert!(ss > 0);
        let rop = p.reorder_point(20.0, 5.0);
        assert!(rop > (20.0 * 7.0) as i64);
        assert_eq!(p.round_order_qty(1), 10);
        assert_eq!(p.round_order_qty(11), 15);
        assert_eq!(p.round_order_qty(15), 15);
    }

    #[test]
    fn eoq_calculation() {
        let input = EoqInput::new(1000.0, 50.0, 2.0).unwrap();
        let eoq = input.eoq();
        // sqrt(2*1000*50/2) = sqrt(50000) ~ 223.6068
        assert!((eoq - 223.6068).abs() < 0.01);
    }

    #[test]
    fn planner_recommends_reorder() {
        let mut planner = ReplenishmentPlanner::with_default_policy(
            ReorderPolicy::new(5.0, 1.65, 1, 1).unwrap(),
        );
        for d in 1..=10 {
            planner.record_demand(&sku("SKU-1"), d, 10).unwrap();
        }
        planner
            .set_eoq_input(&sku("SKU-1"), EoqInput::new(3650.0, 25.0, 2.0).unwrap());
        let rec = planner.recommend(&sku("SKU-1"), 5).unwrap();
        assert!(rec.should_reorder);
        assert!(rec.recommended_order_qty > 0);
        assert!(rec.reorder_point > 0);
    }

    #[test]
    fn planner_no_reorder_when_stocked() {
        let mut planner = ReplenishmentPlanner::with_default_policy(
            ReorderPolicy::new(2.0, 1.0, 1, 1).unwrap(),
        );
        planner.record_demand(&sku("SKU-1"), 1, 5).unwrap();
        let rec = planner.recommend(&sku("SKU-1"), 1000).unwrap();
        assert!(!rec.should_reorder);
        assert_eq!(rec.recommended_order_qty, 0);
    }
}
