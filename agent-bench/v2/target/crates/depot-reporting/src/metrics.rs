//! Metrics primitives.
//!
//! The module provides lightweight in-memory metric types commonly used by reports:
//! - [`Counter`]: monotonic non-negative accumulator.
//! - [`Gauge`]: point-in-time value that can go up or down.
//! - [`Histogram`]: fixed-boundary bucket counts plus sample retention for
//!   percentile computation.
//!
//! Percentiles are computed from sorted retained samples using the nearest-rank
//! method on a 1-based rank (`ceil(p/100 * n)`), which is deterministic and easy to
//! explain in operational reports.

use depot_core::{DomainError, DomainResult};
use std::fmt;

/// Monotonic counter.
///
/// Counters reject negative increments and use saturating arithmetic on overflow
/// to keep reporting pipelines robust in the presence of bad input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counter {
    name: String,
    value: u64,
}

impl Counter {
    /// Creates a counter with value zero.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: 0,
        }
    }

    /// Counter name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Current value.
    pub fn value(&self) -> u64 {
        self.value
    }

    /// Increments by one.
    pub fn inc(&mut self) {
        self.value = self.value.saturating_add(1);
    }

    /// Adds a non-negative delta.
    pub fn add(&mut self, delta: u64) {
        self.value = self.value.saturating_add(delta);
    }

    /// Adds a signed delta, rejecting negative values.
    pub fn add_checked(&mut self, delta: i64) -> DomainResult<u64> {
        if delta < 0 {
            return Err(DomainError::invalid(
                "counter_delta",
                format!("counter {} cannot decrease by {}", self.name, delta),
            ));
        }
        self.add(delta as u64);
        Ok(self.value)
    }

    /// Resets to zero.
    pub fn reset(&mut self) {
        self.value = 0;
    }
}

impl fmt::Display for Counter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}={}", self.name, self.value)
    }
}

/// Point-in-time gauge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gauge {
    name: String,
    value: i64,
}

impl Gauge {
    /// Creates a gauge with initial value zero.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: 0,
        }
    }

    /// Creates a gauge with an explicit initial value.
    pub fn with_value(name: impl Into<String>, value: i64) -> Self {
        Self {
            name: name.into(),
            value,
        }
    }

    /// Gauge name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Current value.
    pub fn value(&self) -> i64 {
        self.value
    }

    /// Sets the gauge value.
    pub fn set(&mut self, value: i64) {
        self.value = value;
    }

    /// Adds a delta (positive or negative).
    pub fn add(&mut self, delta: i64) {
        self.value = self.value.saturating_add(delta);
    }

    /// Subtracts a delta.
    pub fn sub(&mut self, delta: i64) {
        self.value = self.value.saturating_sub(delta);
    }
}

impl fmt::Display for Gauge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}={}", self.name, self.value)
    }
}

/// Percentile summary for a sample set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Percentiles {
    /// 50th percentile (median by nearest-rank).
    pub p50: i64,
    /// 90th percentile.
    pub p90: i64,
    /// 99th percentile.
    pub p99: i64,
}

impl Percentiles {
    /// Computes p50/p90/p99 from sorted samples.
    ///
    /// Returns `None` for empty samples.
    pub fn from_sorted(sorted: &[i64]) -> Option<Self> {
        if sorted.is_empty() {
            return None;
        }
        Some(Self {
            p50: percentile_sorted(sorted, 50)?,
            p90: percentile_sorted(sorted, 90)?,
            p99: percentile_sorted(sorted, 99)?,
        })
    }
}

/// Immutable histogram snapshot for reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistogramSnapshot {
    /// Histogram name.
    pub name: String,
    /// Number of observed samples.
    pub count: u64,
    /// Sum of observed samples.
    pub sum: i64,
    /// Minimum sample, if any.
    pub min: Option<i64>,
    /// Maximum sample, if any.
    pub max: Option<i64>,
    /// Fixed upper boundaries (inclusive by convention for bucket assignment).
    pub boundaries: Vec<i64>,
    /// Counts per boundary bucket. Length is `boundaries.len() + 1` for overflow.
    pub bucket_counts: Vec<u64>,
    /// Percentiles computed from retained samples.
    pub percentiles: Option<Percentiles>,
}

impl HistogramSnapshot {
    /// Returns the arithmetic mean as `f64`, or `None` when empty.
    pub fn mean(&self) -> Option<f64> {
        if self.count == 0 {
            None
        } else {
            Some(self.sum as f64 / self.count as f64)
        }
    }

    /// Returns the overflow bucket count (samples above last boundary).
    pub fn overflow_count(&self) -> u64 {
        self.bucket_counts.last().copied().unwrap_or(0)
    }
}

/// Fixed-boundary histogram.
///
/// Boundaries must be strictly ascending. Each observed sample increments the
/// first bucket whose boundary is `>= sample`; values above the last boundary go
/// to the overflow bucket. The histogram retains all observed samples so report
/// callers can compute exact percentiles for the retained window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    name: String,
    boundaries: Vec<i64>,
    bucket_counts: Vec<u64>,
    samples: Vec<i64>,
    sum: i64,
    min: Option<i64>,
    max: Option<i64>,
}

impl Histogram {
    /// Creates a histogram with fixed ascending boundaries.
    pub fn new(name: impl Into<String>, boundaries: Vec<i64>) -> DomainResult<Self> {
        validate_boundaries(&boundaries)?;
        let bucket_counts = vec![0; boundaries.len() + 1];
        Ok(Self {
            name: name.into(),
            boundaries,
            bucket_counts,
            samples: Vec::new(),
            sum: 0,
            min: None,
            max: None,
        })
    }

    /// Creates a histogram with evenly spaced integer boundaries.
    ///
    /// `start` is the first boundary, `step` is added `count - 1` times.
    pub fn linear(
        name: impl Into<String>,
        start: i64,
        step: i64,
        count: usize,
    ) -> DomainResult<Self> {
        if count == 0 {
            return Err(DomainError::invalid(
                "histogram_boundaries",
                "at least one boundary is required",
            ));
        }
        if step <= 0 {
            return Err(DomainError::invalid(
                "histogram_step",
                format!("step must be > 0, got {step}"),
            ));
        }
        let mut boundaries = Vec::with_capacity(count);
        let mut cur = start;
        for _ in 0..count {
            boundaries.push(cur);
            cur = cur.saturating_add(step);
        }
        Self::new(name, boundaries)
    }

    /// Histogram name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Boundary values.
    pub fn boundaries(&self) -> &[i64] {
        &self.boundaries
    }

    /// Bucket counts, including overflow as the last element.
    pub fn bucket_counts(&self) -> &[u64] {
        &self.bucket_counts
    }

    /// Number of observed samples.
    pub fn count(&self) -> u64 {
        self.samples.len() as u64
    }

    /// Sum of observed samples.
    pub fn sum(&self) -> i64 {
        self.sum
    }

    /// Minimum observed sample.
    pub fn min(&self) -> Option<i64> {
        self.min
    }

    /// Maximum observed sample.
    pub fn max(&self) -> Option<i64> {
        self.max
    }

    /// Observes one sample.
    pub fn observe(&mut self, value: i64) {
        let idx = bucket_index(&self.boundaries, value);
        self.bucket_counts[idx] = self.bucket_counts[idx].saturating_add(1);
        self.samples.push(value);
        self.sum = self.sum.saturating_add(value);
        self.min = Some(self.min.map_or(value, |m| m.min(value)));
        self.max = Some(self.max.map_or(value, |m| m.max(value)));
    }

    /// Observes the same sample multiple times.
    pub fn observe_n(&mut self, value: i64, n: u64) {
        for _ in 0..n {
            self.observe(value);
        }
    }

    /// Returns a sorted copy of retained samples.
    pub fn sorted_samples(&self) -> Vec<i64> {
        let mut out = self.samples.clone();
        out.sort_unstable();
        out
    }

    /// Computes p50/p90/p99 from retained samples.
    pub fn percentiles(&self) -> Option<Percentiles> {
        if self.samples.is_empty() {
            return None;
        }
        let sorted = self.sorted_samples();
        Percentiles::from_sorted(&sorted)
    }

    /// Computes a percentile in range 1..=100 using nearest-rank.
    pub fn percentile(&self, p: u32) -> DomainResult<Option<i64>> {
        if !(1..=100).contains(&p) {
            return Err(DomainError::invalid(
                "percentile",
                format!("percentile must be in 1..=100, got {p}"),
            ));
        }
        if self.samples.is_empty() {
            return Ok(None);
        }
        let sorted = self.sorted_samples();
        Ok(percentile_sorted(&sorted, p))
    }

    /// Captures an immutable snapshot.
    pub fn snapshot(&self) -> HistogramSnapshot {
        HistogramSnapshot {
            name: self.name.clone(),
            count: self.count(),
            sum: self.sum,
            min: self.min,
            max: self.max,
            boundaries: self.boundaries.clone(),
            bucket_counts: self.bucket_counts.clone(),
            percentiles: self.percentiles(),
        }
    }

    /// Resets all counts and samples.
    pub fn reset(&mut self) {
        for c in &mut self.bucket_counts {
            *c = 0;
        }
        self.samples.clear();
        self.sum = 0;
        self.min = None;
        self.max = None;
    }
}

fn validate_boundaries(boundaries: &[i64]) -> DomainResult<()> {
    if boundaries.is_empty() {
        return Err(DomainError::invalid(
            "histogram_boundaries",
            "at least one boundary is required",
        ));
    }
    for pair in boundaries.windows(2) {
        if pair[0] >= pair[1] {
            return Err(DomainError::invalid(
                "histogram_boundaries",
                format!(
                    "boundaries must be strictly ascending: {} >= {}",
                    pair[0], pair[1]
                ),
            ));
        }
    }
    Ok(())
}

fn bucket_index(boundaries: &[i64], value: i64) -> usize {
    for (idx, boundary) in boundaries.iter().enumerate() {
        if value <= *boundary {
            return idx;
        }
    }
    boundaries.len()
}

fn percentile_sorted(sorted: &[i64], p: u32) -> Option<i64> {
    if sorted.is_empty() {
        return None;
    }
    let n = sorted.len();
    // Nearest-rank: rank = ceil(p/100 * n), 1-based.
    let rank = ((p as usize) * n).div_ceil(100).max(1);
    let idx = rank.min(n) - 1;
    sorted.get(idx).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_rejects_negative() {
        let mut c = Counter::new("req");
        c.inc();
        c.add(2);
        assert_eq!(c.value(), 3);
        let err = c.add_checked(-1).unwrap_err();
        assert_eq!(err.code(), "invalid");
    }

    #[test]
    fn histogram_bucket_assignment() {
        let mut h = Histogram::new("latency_ms", vec![10, 50, 100]).unwrap();
        h.observe(5);
        h.observe(10);
        h.observe(50);
        h.observe(51);
        h.observe(500);
        assert_eq!(h.bucket_counts(), &[2, 1, 1, 1]);
        assert_eq!(h.count(), 5);
    }

    #[test]
    fn percentile_nearest_rank() {
        let mut h = Histogram::new("x", vec![100]).unwrap();
        for v in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
            h.observe(v);
        }
        let p = h.percentiles().unwrap();
        assert_eq!(p.p50, 5);
        assert_eq!(p.p90, 9);
        assert_eq!(p.p99, 10);
    }
}
