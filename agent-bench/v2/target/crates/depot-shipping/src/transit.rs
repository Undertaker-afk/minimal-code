//! Business-day calendars and transit-time estimation.
//!
//! Transit estimates are computed in business days from a shipment timestamp.
//! The calendar is deterministic: holidays are explicit dates supplied by the
//! caller or built from known static sets.

use depot_core::{DomainError, DomainResult, Timestamp};
use std::collections::BTreeSet;
use std::fmt;

/// A calendar date represented as year-month-day in UTC.
///
/// Shipping transit calculations operate at day granularity; timestamps are
/// converted to UTC day indexes via [`depot_core::Timestamp::day_index`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl CalendarDate {
    /// Creates and validates a calendar date.
    pub fn new(year: i32, month: u8, day: u8) -> DomainResult<Self> {
        if !(1..=12).contains(&month) {
            return Err(DomainError::invalid("month", "must be in 1..=12"));
        }
        let max_day = days_in_month(year, month);
        if !(1..=max_day).contains(&day) {
            return Err(DomainError::invalid(
                "day",
                format!("must be in 1..={max_day} for {year}-{month:02}"),
            ));
        }
        Ok(Self { year, month, day })
    }

    /// Converts a Unix-epoch day index (UTC) to a calendar date.
    pub fn from_day_index(days: i64) -> Self {
        // Civil date algorithm from Howard Hinnant, public domain.
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u32;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + if m <= 2 { 1 } else { 0 };
        Self {
            year: year as i32,
            month: m as u8,
            day: d as u8,
        }
    }

    /// Converts to Unix-epoch day index (UTC).
    pub fn day_index(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u32;
        let m = self.month as u32;
        let d = self.day as u32;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe as i64 - 719_468
    }

    /// Day of week as 0=Monday .. 6=Sunday.
    pub fn weekday_index(self) -> u8 {
        let days = self.day_index();
        // Unix epoch day 0 (1970-01-01) was a Thursday.
        (days + 3).rem_euclid(7) as u8
    }

    /// Returns true for Saturday/Sunday.
    pub fn is_weekend(self) -> bool {
        matches!(self.weekday_index(), 5 | 6)
    }

    /// Next calendar day.
    pub fn next_day(self) -> Self {
        Self::from_day_index(self.day_index() + 1)
    }

    /// Previous calendar day.
    pub fn prev_day(self) -> Self {
        Self::from_day_index(self.day_index() - 1)
    }
}

impl fmt::Display for CalendarDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// A set of non-business holidays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HolidayCalendar {
    dates: BTreeSet<CalendarDate>,
}

impl HolidayCalendar {
    /// Creates an empty calendar.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a holiday date.
    pub fn add(&mut self, date: CalendarDate) {
        self.dates.insert(date);
    }

    /// Builder-style add.
    pub fn with_holiday(mut self, date: CalendarDate) -> Self {
        self.add(date);
        self
    }

    /// Returns true if the date is a configured holiday.
    pub fn contains(&self, date: CalendarDate) -> bool {
        self.dates.contains(&date)
    }

    /// Number of holidays.
    pub fn len(&self) -> usize {
        self.dates.len()
    }

    /// Whether empty.
    pub fn is_empty(&self) -> bool {
        self.dates.is_empty()
    }

    /// Iterates holidays in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = CalendarDate> + '_ {
        self.dates.iter().copied()
    }
}

/// Business-day calendar combining weekends and holidays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BusinessCalendar {
    holidays: HolidayCalendar,
}

impl BusinessCalendar {
    /// Creates a calendar with no holidays.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a calendar with the given holiday set.
    pub fn with_holidays(holidays: HolidayCalendar) -> Self {
        Self { holidays }
    }

    /// Adds a holiday.
    pub fn add_holiday(&mut self, date: CalendarDate) {
        self.holidays.add(date);
    }

    /// Returns true when the date is a business day.
    pub fn is_business_day(&self, date: CalendarDate) -> bool {
        !date.is_weekend() && !self.holidays.contains(date)
    }

    /// Rolls forward to the next business day, returning the same date if it is
    /// already a business day.
    pub fn roll_forward(&self, mut date: CalendarDate) -> CalendarDate {
        while !self.is_business_day(date) {
            date = date.next_day();
        }
        date
    }

    /// Adds business days to a start date. The start date is rolled forward to a
    /// business day before counting. A zero-day transit returns the rolled start.
    pub fn add_business_days(&self, start: CalendarDate, business_days: u32) -> CalendarDate {
        let mut current = self.roll_forward(start);
        for _ in 0..business_days {
            current = current.next_day();
            current = self.roll_forward(current);
        }
        current
    }

    /// Counts business days between `start` (inclusive, rolled forward) and
    /// `end` (inclusive). Returns 0 if `end < start`.
    pub fn business_days_between(&self, start: CalendarDate, end: CalendarDate) -> u32 {
        let start = self.roll_forward(start);
        if end < start {
            return 0;
        }
        let mut count = 0u32;
        let mut cur = start;
        while cur <= end {
            if self.is_business_day(cur) {
                count += 1;
            }
            cur = cur.next_day();
        }
        count
    }

    /// Access the underlying holiday calendar.
    pub fn holidays(&self) -> &HolidayCalendar {
        &self.holidays
    }
}

/// A transit estimate in business days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitEstimate {
    /// Earliest pickup/ship date considered.
    pub ship_date: CalendarDate,
    /// Estimated delivery date.
    pub delivery_date: CalendarDate,
    /// Business days in transit.
    pub business_days: u32,
}

impl TransitEstimate {
    /// Computes a transit estimate from a timestamp and business-day count.
    pub fn from_timestamp(
        shipped_at: Timestamp,
        business_days: u32,
        calendar: &BusinessCalendar,
    ) -> Self {
        let ship_date = CalendarDate::from_day_index(shipped_at.day_index());
        let delivery_date = calendar.add_business_days(ship_date, business_days);
        Self {
            ship_date,
            delivery_date,
            business_days,
        }
    }

    /// Calendar days between ship and delivery.
    pub fn calendar_days(&self) -> u32 {
        let diff = self.delivery_date.day_index() - self.ship_date.day_index();
        u32::try_from(diff.max(0)).unwrap_or(u32::MAX)
    }
}

/// Builds a small sample holiday calendar for a year.
///
/// This is intentionally not country-complete; it provides deterministic common
/// holidays useful for tests and examples.
pub fn sample_holidays(year: i32) -> DomainResult<HolidayCalendar> {
    let mut cal = HolidayCalendar::new();
    cal.add(CalendarDate::new(year, 1, 1)?); // New Year
    cal.add(CalendarDate::new(year, 5, 1)?); // Labour Day
    cal.add(CalendarDate::new(year, 12, 25)?); // Christmas
    cal.add(CalendarDate::new(year, 12, 26)?); // Boxing/St Stephen
    Ok(cal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_date_round_trip() {
        let d = CalendarDate::new(2026, 11, 30).unwrap();
        let idx = d.day_index();
        assert_eq!(CalendarDate::from_day_index(idx), d);
        assert_eq!(d.to_string(), "2026-11-30");
    }

    #[test]
    fn weekend_and_holiday_detection() {
        let mut cal = BusinessCalendar::new();
        cal.add_holiday(CalendarDate::new(2026, 12, 25).unwrap());
        assert!(!cal.is_business_day(CalendarDate::new(2026, 12, 26).unwrap())); // Saturday in 2026? 26 is Sat
        assert!(!cal.is_business_day(CalendarDate::new(2026, 12, 25).unwrap()));
        assert!(cal.is_business_day(CalendarDate::new(2026, 11, 30).unwrap()));
    }

    #[test]
    fn add_business_days_skips_weekend_and_holiday() {
        let mut holidays = HolidayCalendar::new();
        holidays.add(CalendarDate::new(2026, 12, 25).unwrap());
        let cal = BusinessCalendar::with_holidays(holidays);
        // 2026-12-24 is Thu, +2 business days should skip 25 holiday + weekend -> 29 Tue? Let's compute.
        let start = CalendarDate::new(2026, 12, 24).unwrap();
        let delivery = cal.add_business_days(start, 2);
        assert_eq!(delivery, CalendarDate::new(2026, 12, 29).unwrap());
    }

    #[test]
    fn transit_estimate_from_timestamp() {
        let cal = BusinessCalendar::new();
        let ts = Timestamp::from_millis(CalendarDate::new(2026, 11, 30).unwrap().day_index() * 86_400_000);
        let est = TransitEstimate::from_timestamp(ts, 3, &cal);
        assert_eq!(est.ship_date, CalendarDate::new(2026, 11, 30).unwrap());
        assert_eq!(est.delivery_date, CalendarDate::new(2026, 12, 3).unwrap());
    }
}
