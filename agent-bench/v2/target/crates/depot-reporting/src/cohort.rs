//! Cohort retention analysis.
//!
//! Cohorts group entities by acquisition period and track whether they were active
//! in subsequent periods. This module is input-driven: callers provide acquisition
//! and activity timestamps for entity keys.

use crate::buckets::{Bucket, BucketGranularity, BucketRange};
use depot_core::{DomainError, DomainResult, Timestamp};
use std::collections::{BTreeMap, BTreeSet};

/// Period granularity for cohort analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CohortPeriod {
    /// Daily cohorts.
    Day,
    /// ISO week cohorts.
    Week,
    /// Monthly cohorts.
    Month,
}

impl CohortPeriod {
    /// Converts to a bucket granularity.
    pub fn bucket_granularity(self) -> BucketGranularity {
        match self {
            Self::Day => BucketGranularity::Day,
            Self::Week => BucketGranularity::Week,
            Self::Month => BucketGranularity::Month,
        }
    }

    /// Parses from string.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "day" | "d" => Ok(Self::Day),
            "week" | "w" | "iso-week" => Ok(Self::Week),
            "month" | "m" => Ok(Self::Month),
            other => Err(DomainError::invalid(
                "cohort_period",
                format!("unknown cohort period {other:?}"),
            )),
        }
    }

    /// Stable name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

/// A cohort subject acquisition event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CohortAcquisition {
    /// Stable subject identifier (customer id, account id, etc.).
    pub subject: String,
    /// Acquisition timestamp.
    pub acquired_at: Timestamp,
}

impl CohortAcquisition {
    /// Creates an acquisition event.
    pub fn new(subject: impl Into<String>, acquired_at: Timestamp) -> DomainResult<Self> {
        let subject = subject.into();
        if subject.trim().is_empty() {
            return Err(DomainError::invalid("cohort.subject", "subject must not be empty"));
        }
        Ok(Self { subject, acquired_at })
    }
}

/// A cohort subject activity event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CohortActivity {
    /// Stable subject identifier.
    pub subject: String,
    /// Activity timestamp.
    pub active_at: Timestamp,
}

impl CohortActivity {
    /// Creates an activity event.
    pub fn new(subject: impl Into<String>, active_at: Timestamp) -> DomainResult<Self> {
        let subject = subject.into();
        if subject.trim().is_empty() {
            return Err(DomainError::invalid("cohort.subject", "subject must not be empty"));
        }
        Ok(Self { subject, active_at })
    }
}

/// One retention cell for a cohort period offset.
#[derive(Debug, Clone, PartialEq)]
pub struct CohortCell {
    /// Period offset from acquisition cohort (0 = acquisition period).
    pub period_index: usize,
    /// Bucket for this period.
    pub bucket: Bucket,
    /// Active unique subjects in this period.
    pub active_subjects: u64,
    /// Cohort size (subjects acquired in cohort period).
    pub cohort_size: u64,
    /// Retention rate as fraction 0.0..=1.0.
    pub retention_rate: f64,
}

impl CohortCell {
    /// Retention as percentage 0.0..=100.0.
    pub fn retention_pct(&self) -> f64 {
        self.retention_rate * 100.0
    }
}

/// One cohort row.
#[derive(Debug, Clone, PartialEq)]
pub struct CohortRow {
    /// Acquisition bucket.
    pub cohort_bucket: Bucket,
    /// Unique acquired subjects.
    pub cohort_size: u64,
    /// Retention cells by period index.
    pub cells: Vec<CohortCell>,
}

impl CohortRow {
    /// Returns a cell by period index.
    pub fn cell(&self, period_index: usize) -> Option<&CohortCell> {
        self.cells.iter().find(|c| c.period_index == period_index)
    }
}

/// Cohort retention table.
#[derive(Debug, Clone, PartialEq)]
pub struct CohortRetentionTable {
    /// Cohort period granularity.
    pub period: CohortPeriod,
    /// Maximum period offset included.
    pub max_periods: usize,
    /// Rows ordered by cohort bucket.
    pub rows: Vec<CohortRow>,
}

impl CohortRetentionTable {
    /// Returns a row for the given cohort bucket.
    pub fn row(&self, bucket: &Bucket) -> Option<&CohortRow> {
        self.rows.iter().find(|r| &r.cohort_bucket == bucket)
    }

    /// Returns average retention for a period index across cohorts with that cell.
    pub fn average_retention(&self, period_index: usize) -> Option<f64> {
        let mut sum = 0.0;
        let mut count = 0u64;
        for row in &self.rows {
            if let Some(cell) = row.cell(period_index) {
                sum += cell.retention_rate;
                count += 1;
            }
        }
        if count == 0 {
            None
        } else {
            Some(sum / count as f64)
        }
    }

    /// Returns number of cohorts.
    pub fn cohort_count(&self) -> usize {
        self.rows.len()
    }
}

/// Builds a cohort retention table.
///
/// - `acquisitions`: first acquisition per subject is used.
/// - `activities`: any activity in a period counts as retained for that period.
/// - `period`: cohort/retention period granularity.
/// - `max_periods`: number of offsets to include (0 includes only period 0).
///
/// Cohorts are built for acquisition buckets present in the input.
pub fn build_cohort_retention(
    acquisitions: &[CohortAcquisition],
    activities: &[CohortActivity],
    period: CohortPeriod,
    max_periods: usize,
) -> DomainResult<CohortRetentionTable> {
    let granularity = period.bucket_granularity();

    // Deduplicate acquisitions by subject, keeping earliest.
    let mut first_acquisition: BTreeMap<String, Timestamp> = BTreeMap::new();
    for acq in acquisitions {
        if acq.subject.trim().is_empty() {
            return Err(DomainError::invalid("cohort.subject", "subject must not be empty"));
        }
        match first_acquisition.get(&acq.subject) {
            Some(existing) if *existing <= acq.acquired_at => {}
            _ => {
                first_acquisition.insert(acq.subject.clone(), acq.acquired_at);
            }
        }
    }

    let mut cohort_members: BTreeMap<Bucket, BTreeSet<String>> = BTreeMap::new();
    let mut subject_cohort: BTreeMap<String, Bucket> = BTreeMap::new();
    for (subject, ts) in &first_acquisition {
        let bucket = Bucket::for_timestamp(*ts, granularity);
        cohort_members
            .entry(bucket)
            .or_default()
            .insert(subject.clone());
        subject_cohort.insert(subject.clone(), bucket);
    }

    // subject -> set of active buckets
    let mut active_buckets: BTreeMap<String, BTreeSet<Bucket>> = BTreeMap::new();
    for act in activities {
        if act.subject.trim().is_empty() {
            return Err(DomainError::invalid("cohort.subject", "subject must not be empty"));
        }
        if !subject_cohort.contains_key(&act.subject) {
            continue;
        }
        let bucket = Bucket::for_timestamp(act.active_at, granularity);
        active_buckets
            .entry(act.subject.clone())
            .or_default()
            .insert(bucket);
    }

    let mut rows = Vec::new();
    for (cohort_bucket, members) in &cohort_members {
        let cohort_size = members.len() as u64;
        let mut cells = Vec::with_capacity(max_periods + 1);
        for period_index in 0..=max_periods {
            let bucket = nth_bucket_after(*cohort_bucket, period_index);
            let mut active_subjects = 0u64;
            for subject in members {
                let is_active = active_buckets
                    .get(subject)
                    .map(|buckets| buckets.contains(&bucket))
                    .unwrap_or(false);
                if is_active {
                    active_subjects += 1;
                }
            }
            let retention_rate = if cohort_size == 0 {
                0.0
            } else {
                active_subjects as f64 / cohort_size as f64
            };
            cells.push(CohortCell {
                period_index,
                bucket,
                active_subjects,
                cohort_size,
                retention_rate,
            });
        }
        rows.push(CohortRow {
            cohort_bucket: *cohort_bucket,
            cohort_size,
            cells,
        });
    }

    Ok(CohortRetentionTable {
        period,
        max_periods,
        rows,
    })
}

/// Builds a cohort retention table constrained to an acquisition range.
///
/// Acquisitions outside `range` are ignored. Activities for retained subjects are
/// still considered.
pub fn build_cohort_retention_in_range(
    acquisitions: &[CohortAcquisition],
    activities: &[CohortActivity],
    period: CohortPeriod,
    range: BucketRange,
    max_periods: usize,
) -> DomainResult<CohortRetentionTable> {
    let granularity = period.bucket_granularity();
    if range.start.granularity() != granularity {
        return Err(DomainError::invalid(
            "cohort_range",
            format!(
                "range granularity {} does not match period {}",
                range.start.granularity(),
                granularity
            ),
        ));
    }
    let filtered: Vec<CohortAcquisition> = acquisitions
        .iter()
        .filter(|a| {
            let b = Bucket::for_timestamp(a.acquired_at, granularity);
            b >= range.start && b <= range.end
        })
        .cloned()
        .collect();
    let mut table = build_cohort_retention(&filtered, activities, period, max_periods)?;

    // Ensure empty cohorts in range are present for reporting continuity.
    let mut present: BTreeSet<Bucket> = table.rows.iter().map(|r| r.cohort_bucket).collect();
    for bucket in range.buckets() {
        if present.insert(bucket) {
            let mut cells = Vec::with_capacity(max_periods + 1);
            for period_index in 0..=max_periods {
                let cell_bucket = nth_bucket_after(bucket, period_index);
                cells.push(CohortCell {
                    period_index,
                    bucket: cell_bucket,
                    active_subjects: 0,
                    cohort_size: 0,
                    retention_rate: 0.0,
                });
            }
            table.rows.push(CohortRow {
                cohort_bucket: bucket,
                cohort_size: 0,
                cells,
            });
        }
    }
    table.rows.sort_by_key(|r| r.cohort_bucket);
    Ok(table)
}

fn nth_bucket_after(bucket: Bucket, n: usize) -> Bucket {
    let mut cur = bucket;
    for _ in 0..n {
        cur = cur.next();
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(day: i64) -> Timestamp {
        Timestamp::from_millis(day * 86_400_000)
    }

    #[test]
    fn retention_basic() {
        let acq = vec![
            CohortAcquisition::new("u1", ts(0)).unwrap(),
            CohortAcquisition::new("u2", ts(0)).unwrap(),
        ];
        let act = vec![
            CohortActivity::new("u1", ts(0)).unwrap(),
            CohortActivity::new("u1", ts(1)).unwrap(),
            CohortActivity::new("u2", ts(0)).unwrap(),
        ];
        let table = build_cohort_retention(&acq, &act, CohortPeriod::Day, 1).unwrap();
        assert_eq!(table.rows.len(), 1);
        let row = &table.rows[0];
        assert_eq!(row.cohort_size, 2);
        assert_eq!(row.cell(0).unwrap().active_subjects, 2);
        assert_eq!(row.cell(1).unwrap().active_subjects, 1);
    }

    #[test]
    fn ignores_unknown_activity_subjects() {
        let acq = vec![CohortAcquisition::new("u1", ts(0)).unwrap()];
        let act = vec![CohortActivity::new("unknown", ts(0)).unwrap()];
        let table = build_cohort_retention(&acq, &act, CohortPeriod::Day, 0).unwrap();
        assert_eq!(table.rows[0].cell(0).unwrap().active_subjects, 0);
    }
}
