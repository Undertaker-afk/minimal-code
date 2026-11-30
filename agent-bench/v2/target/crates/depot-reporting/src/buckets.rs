//! Time bucketing utilities.
//!
//! Reporting pipelines typically aggregate events into fixed calendar buckets. This
//! module converts [`Timestamp`] values into day, ISO week, or month buckets,
//! generates contiguous bucket ranges, and fills gaps in sparse series.

use depot_core::{DomainError, DomainResult, Timestamp};
use std::collections::BTreeMap;
use std::fmt;

/// Supported bucketing granularities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BucketGranularity {
    /// UTC day bucket.
    Day,
    /// ISO-8601 week bucket (week starts Monday; week 1 contains Jan 4).
    Week,
    /// Proleptic Gregorian month bucket.
    Month,
}

impl BucketGranularity {
    /// Parses a granularity name.
    ///
    /// Accepted values (case-insensitive): `day`, `week`, `iso-week`, `month`.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "day" | "d" => Ok(Self::Day),
            "week" | "iso-week" | "isoweek" | "w" => Ok(Self::Week),
            "month" | "m" => Ok(Self::Month),
            other => Err(DomainError::invalid(
                "bucket_granularity",
                format!("unknown granularity {other:?}"),
            )),
        }
    }

    /// Stable machine-readable name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

impl fmt::Display for BucketGranularity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A calendar bucket key.
///
/// Buckets are ordered chronologically by their natural key: day index, ISO
/// week ordinal, or month ordinal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bucket {
    /// UTC day identified by days since Unix epoch.
    Day { day_index: i64 },
    /// ISO week identified by year and week number (1-53).
    Week { iso_year: i32, iso_week: u32 },
    /// Month identified by year and month number (1-12).
    Month { year: i32, month: u32 },
}

impl Bucket {
    /// Returns the bucket containing `ts` for the requested granularity.
    pub fn for_timestamp(ts: Timestamp, granularity: BucketGranularity) -> Self {
        match granularity {
            BucketGranularity::Day => Self::Day {
                day_index: ts.day_index(),
            },
            BucketGranularity::Week => {
                let (iso_year, iso_week) = iso_week_from_day_index(ts.day_index());
                Self::Week { iso_year, iso_week }
            }
            BucketGranularity::Month => {
                let (year, month, _) = civil_from_days(ts.day_index());
                Self::Month { year, month }
            }
        }
    }

    /// Returns the granularity of this bucket.
    pub fn granularity(self) -> BucketGranularity {
        match self {
            Self::Day { .. } => BucketGranularity::Day,
            Self::Week { .. } => BucketGranularity::Week,
            Self::Month { .. } => BucketGranularity::Month,
        }
    }

    /// Inclusive start timestamp of the bucket (UTC midnight / month start).
    pub fn start_timestamp(self) -> Timestamp {
        Timestamp::from_millis(self.start_day_index() * 86_400_000)
    }

    /// Exclusive end timestamp of the bucket.
    pub fn end_timestamp(self) -> Timestamp {
        Timestamp::from_millis(self.end_day_index_exclusive() * 86_400_000)
    }

    /// Inclusive start day index.
    pub fn start_day_index(self) -> i64 {
        match self {
            Self::Day { day_index } => day_index,
            Self::Week { iso_year, iso_week } => iso_week_start_day_index(iso_year, iso_week),
            Self::Month { year, month } => days_from_civil(year, month, 1),
        }
    }

    /// Exclusive end day index.
    pub fn end_day_index_exclusive(self) -> i64 {
        match self {
            Self::Day { day_index } => day_index + 1,
            Self::Week { iso_year, iso_week } => iso_week_start_day_index(iso_year, iso_week) + 7,
            Self::Month { year, month } => {
                let (ny, nm) = next_month(year, month);
                days_from_civil(ny, nm, 1)
            }
        }
    }

    /// Returns the next bucket of the same granularity.
    pub fn next(self) -> Self {
        match self {
            Self::Day { day_index } => Self::Day {
                day_index: day_index + 1,
            },
            Self::Week { iso_year, iso_week } => {
                let start = iso_week_start_day_index(iso_year, iso_week) + 7;
                let (y, w) = iso_week_from_day_index(start);
                Self::Week {
                    iso_year: y,
                    iso_week: w,
                }
            }
            Self::Month { year, month } => {
                let (year, month) = next_month(year, month);
                Self::Month { year, month }
            }
        }
    }

    /// Returns the previous bucket of the same granularity.
    pub fn previous(self) -> Self {
        match self {
            Self::Day { day_index } => Self::Day {
                day_index: day_index - 1,
            },
            Self::Week { iso_year, iso_week } => {
                let start = iso_week_start_day_index(iso_year, iso_week) - 7;
                let (y, w) = iso_week_from_day_index(start);
                Self::Week {
                    iso_year: y,
                    iso_week: w,
                }
            }
            Self::Month { year, month } => {
                let (year, month) = prev_month(year, month);
                Self::Month { year, month }
            }
        }
    }

    /// Stable human-readable key, useful as a report label.
    pub fn key(self) -> String {
        match self {
            Self::Day { day_index } => {
                let (y, m, d) = civil_from_days(day_index);
                format!("{y:04}-{m:02}-{d:02}")
            }
            Self::Week { iso_year, iso_week } => format!("{iso_year:04}-W{iso_week:02}"),
            Self::Month { year, month } => format!("{year:04}-{month:02}"),
        }
    }
}

impl fmt::Display for Bucket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key())
    }
}

/// An inclusive bucket range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BucketRange {
    /// First bucket in the range.
    pub start: Bucket,
    /// Last bucket in the range.
    pub end: Bucket,
}

impl BucketRange {
    /// Creates a range after validating that both buckets have the same granularity
    /// and `start <= end`.
    pub fn new(start: Bucket, end: Bucket) -> DomainResult<Self> {
        if start.granularity() != end.granularity() {
            return Err(DomainError::invalid(
                "bucket_range",
                format!(
                    "granularity mismatch: {} vs {}",
                    start.granularity(),
                    end.granularity()
                ),
            ));
        }
        if start > end {
            return Err(DomainError::invalid(
                "bucket_range",
                format!("start {} must be <= end {}", start.key(), end.key()),
            ));
        }
        Ok(Self { start, end })
    }

    /// Builds a range covering all timestamps in `[start_ts, end_ts]`.
    ///
    /// Returns an error when `start_ts > end_ts`.
    pub fn covering(
        start_ts: Timestamp,
        end_ts: Timestamp,
        granularity: BucketGranularity,
    ) -> DomainResult<Self> {
        if start_ts > end_ts {
            return Err(DomainError::invalid(
                "bucket_range",
                format!("start_ts {} must be <= end_ts {}", start_ts.millis(), end_ts.millis()),
            ));
        }
        let start = Bucket::for_timestamp(start_ts, granularity);
        let end = Bucket::for_timestamp(end_ts, granularity);
        Self::new(start, end)
    }

    /// Returns all buckets in the range, in chronological order.
    pub fn buckets(&self) -> Vec<Bucket> {
        let mut out = Vec::new();
        let mut cur = self.start;
        loop {
            out.push(cur);
            if cur == self.end {
                break;
            }
            cur = cur.next();
        }
        out
    }

    /// Number of buckets in the range.
    pub fn len(&self) -> usize {
        match self.start.granularity() {
            BucketGranularity::Day => (self.end.start_day_index() - self.start.start_day_index())
                as usize
                + 1,
            BucketGranularity::Week => {
                let days = self.end.start_day_index() - self.start.start_day_index();
                (days / 7) as usize + 1
            }
            BucketGranularity::Month => month_distance(self.start, self.end) + 1,
        }
    }

    /// Returns true when the range contains no buckets. Always false for a valid range.
    pub fn is_empty(&self) -> bool {
        false
    }
}

/// A sparse bucketed series.
///
/// Values are stored in a deterministic [`BTreeMap`] keyed by [`Bucket`].
#[derive(Debug, Clone, PartialEq)]
pub struct BucketSeries<T> {
    granularity: BucketGranularity,
    values: BTreeMap<Bucket, T>,
}

impl<T> BucketSeries<T> {
    /// Creates an empty series for a granularity.
    pub fn new(granularity: BucketGranularity) -> Self {
        Self {
            granularity,
            values: BTreeMap::new(),
        }
    }

    /// Returns the series granularity.
    pub fn granularity(&self) -> BucketGranularity {
        self.granularity
    }

    /// Returns the number of populated buckets.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Returns true when no buckets are populated.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Inserts a value for a bucket.
    ///
    /// Returns an error if the bucket granularity does not match the series.
    pub fn insert(&mut self, bucket: Bucket, value: T) -> DomainResult<Option<T>> {
        self.ensure_bucket(bucket)?;
        Ok(self.values.insert(bucket, value))
    }

    /// Gets a reference to a bucket value.
    pub fn get(&self, bucket: &Bucket) -> Option<&T> {
        self.values.get(bucket)
    }

    /// Gets a mutable reference to a bucket value.
    pub fn get_mut(&mut self, bucket: &Bucket) -> Option<&mut T> {
        self.values.get_mut(bucket)
    }

    /// Returns an iterator over populated buckets in chronological order.
    pub fn iter(&self) -> impl Iterator<Item = (&Bucket, &T)> {
        self.values.iter()
    }

    /// Consumes the series and returns populated buckets in chronological order.
    pub fn into_entries(self) -> Vec<(Bucket, T)> {
        self.values.into_iter().collect()
    }

    /// Returns the first populated bucket, if any.
    pub fn first_bucket(&self) -> Option<Bucket> {
        self.values.keys().next().copied()
    }

    /// Returns the last populated bucket, if any.
    pub fn last_bucket(&self) -> Option<Bucket> {
        self.values.keys().next_back().copied()
    }

    fn ensure_bucket(&self, bucket: Bucket) -> DomainResult<()> {
        if bucket.granularity() != self.granularity {
            return Err(DomainError::invalid(
                "bucket",
                format!(
                    "expected {} bucket, got {}",
                    self.granularity,
                    bucket.granularity()
                ),
            ));
        }
        Ok(())
    }
}

impl<T: Clone> BucketSeries<T> {
    /// Returns a dense series over `range`, filling missing buckets with `default`.
    ///
    /// Existing values are cloned; missing buckets receive `default`.
    pub fn fill_gaps(&self, range: BucketRange, default: T) -> DomainResult<Vec<(Bucket, T)>> {
        if range.start.granularity() != self.granularity {
            return Err(DomainError::invalid(
                "bucket_range",
                format!(
                    "range granularity {} does not match series {}",
                    range.start.granularity(),
                    self.granularity
                ),
            ));
        }
        let mut out = Vec::with_capacity(range.len());
        for bucket in range.buckets() {
            let value = self
                .values
                .get(&bucket)
                .cloned()
                .unwrap_or_else(|| default.clone());
            out.push((bucket, value));
        }
        Ok(out)
    }

    /// Fills gaps between the first and last populated bucket.
    ///
    /// Returns an empty vec for an empty series.
    pub fn fill_gaps_auto(&self, default: T) -> DomainResult<Vec<(Bucket, T)>> {
        let Some(start) = self.first_bucket() else {
            return Ok(Vec::new());
        };
        let Some(end) = self.last_bucket() else {
            return Ok(Vec::new());
        };
        let range = BucketRange::new(start, end)?;
        self.fill_gaps(range, default)
    }
}

impl<T> Default for BucketSeries<T> {
    fn default() -> Self {
        Self {
            granularity: BucketGranularity::Day,
            values: BTreeMap::new(),
        }
    }
}

/// Groups timestamped records into buckets.
///
/// Records whose bucket granularity does not match are rejected.
pub fn group_by_bucket<T, F>(
    granularity: BucketGranularity,
    records: impl IntoIterator<Item = T>,
    mut timestamp_of: F,
) -> DomainResult<BTreeMap<Bucket, Vec<T>>>
where
    F: FnMut(&T) -> Timestamp,
{
    let mut grouped: BTreeMap<Bucket, Vec<T>> = BTreeMap::new();
    for record in records {
        let bucket = Bucket::for_timestamp(timestamp_of(&record), granularity);
        grouped.entry(bucket).or_default().push(record);
    }
    Ok(grouped)
}

/// Counts records per bucket and fills missing buckets in `range` with zero.
pub fn bucket_counts<T, F>(
    granularity: BucketGranularity,
    records: impl IntoIterator<Item = T>,
    timestamp_of: F,
    range: BucketRange,
) -> DomainResult<Vec<(Bucket, u64)>>
where
    F: FnMut(&T) -> Timestamp,
{
    if range.start.granularity() != granularity {
        return Err(DomainError::invalid(
            "bucket_range",
            format!(
                "range granularity {} does not match requested {}",
                range.start.granularity(),
                granularity
            ),
        ));
    }
    let grouped = group_by_bucket(granularity, records, timestamp_of)?;
    let mut out = Vec::with_capacity(range.len());
    for bucket in range.buckets() {
        let count = grouped.get(&bucket).map(|v| v.len() as u64).unwrap_or(0);
        out.push((bucket, count));
    }
    Ok(out)
}

fn next_month(year: i32, month: u32) -> (i32, u32) {
    if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

fn prev_month(year: i32, month: u32) -> (i32, u32) {
    if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

fn month_distance(start: Bucket, end: Bucket) -> usize {
    match (start, end) {
        (Bucket::Month { year: sy, month: sm }, Bucket::Month { year: ey, month: em }) => {
            let months = (ey as i64 - sy as i64) * 12 + (em as i64 - sm as i64);
            months.max(0) as usize
        }
        _ => 0,
    }
}

/// Howard Hinnant civil_from_days algorithm, adapted for i64 day index.
/// Returns (year, month, day), month/day 1-based.
pub fn civil_from_days(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m, d)
}

/// Howard Hinnant days_from_civil algorithm, returns days since Unix epoch.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let m = month as i64;
    let d = day as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe as i64 * 365 + yoe as i64 / 4 - yoe as i64 / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Returns day of week where Monday=1 .. Sunday=7 for a civil date.
pub fn weekday_from_civil(year: i32, month: u32, day: u32) -> u32 {
    let days = days_from_civil(year, month, day);
    // 1970-01-01 was Thursday (4).
    let wd = days.rem_euclid(7) as u32; // 0=Thu,1=Fri,2=Sat,3=Sun,4=Mon,5=Tue,6=Wed
    match wd {
        0 => 4,
        1 => 5,
        2 => 6,
        3 => 7,
        4 => 1,
        5 => 2,
        6 => 3,
        _ => unreachable!("rem_euclid(7)"),
    }
}

/// ISO week-numbering year and week for a day index.
pub fn iso_week_from_day_index(day_index: i64) -> (i32, u32) {
    let (year, month, day) = civil_from_days(day_index);
    let weekday = weekday_from_civil(year, month, day) as i64; // Mon=1
    let thursday = day_index + (4 - weekday);
    let jan4 = days_from_civil(year, 1, 4);
    let jan4_wd = weekday_from_civil(year, 1, 4) as i64;
    let week1_monday = jan4 - (jan4_wd - 1);
    let week = ((thursday - week1_monday).div_euclid(7) + 1) as i32;
    if week < 1 {
        let prev_year = year - 1;
        let prev_weeks = iso_weeks_in_year(prev_year);
        return (prev_year, prev_weeks);
    }
    (year, week as u32)
}

/// Day index of Monday for an ISO year/week.
pub fn iso_week_start_day_index(iso_year: i32, iso_week: u32) -> i64 {
    let jan4 = days_from_civil(iso_year, 1, 4);
    let jan4_wd = weekday_from_civil(iso_year, 1, 4) as i64;
    let week1_monday = jan4 - (jan4_wd - 1);
    week1_monday + (iso_week as i64 - 1) * 7
}

/// Validates that an ISO week exists in the given ISO year.
pub fn iso_weeks_in_year(iso_year: i32) -> u32 {
    let jan1_wd = weekday_from_civil(iso_year, 1, 1);
    // Week 53 exists when Jan 1 is a Thursday, or a Wednesday in a leap year.
    if jan1_wd == 4 || (jan1_wd == 3 && is_leap_year(iso_year)) {
        53
    } else {
        52
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip_epoch() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn civil_roundtrip_known_dates() {
        let cases = [
            (-719528, 0, 1, 1),
            (-1, 1969, 12, 31),
            (1, 1970, 1, 2),
            (18993, 2022, 1, 1),
            (19723, 2024, 1, 1),
            (19813, 2024, 3, 31),
        ];
        for (days, y, m, d) in cases {
            assert_eq!(civil_from_days(days), (y, m, d));
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn iso_week_known_values() {
        // 2020-12-31 is in ISO week 2020-W53
        let day = days_from_civil(2020, 12, 31);
        assert_eq!(iso_week_from_day_index(day), (2020, 53));
        // 2021-01-01 is in ISO week 2020-W53
        let day = days_from_civil(2021, 1, 1);
        assert_eq!(iso_week_from_day_index(day), (2020, 53));
        // 2021-01-04 is 2021-W01
        let day = days_from_civil(2021, 1, 4);
        assert_eq!(iso_week_from_day_index(day), (2021, 1));
    }

    #[test]
    fn bucket_keys() {
        let day = Bucket::Day { day_index: 0 };
        assert_eq!(day.key(), "1970-01-01");
        let week = Bucket::Week {
            iso_year: 2024,
            iso_week: 1,
        };
        assert_eq!(week.key(), "2024-W01");
        let month = Bucket::Month {
            year: 2024,
            month: 3,
        };
        assert_eq!(month.key(), "2024-03");
    }

    #[test]
    fn range_fill_gaps() {
        let mut series = BucketSeries::new(BucketGranularity::Day);
        series
            .insert(Bucket::Day { day_index: 0 }, 10i64)
            .unwrap();
        series
            .insert(Bucket::Day { day_index: 2 }, 30i64)
            .unwrap();
        let range = BucketRange::new(Bucket::Day { day_index: 0 }, Bucket::Day { day_index: 2 })
            .unwrap();
        let filled = series.fill_gaps(range, 0).unwrap();
        assert_eq!(filled.len(), 3);
        assert_eq!(filled[1], (Bucket::Day { day_index: 1 }, 0));
    }
}
