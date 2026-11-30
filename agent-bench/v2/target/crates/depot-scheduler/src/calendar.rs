//! Calendar and business-hours windows for scheduling.

use depot_core::{DomainError, DomainResult, Timestamp};

/// Day of week (Monday=0 .. Sunday=6 in ISO order for clarity in windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    pub fn all() -> [Weekday; 7] {
        [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ]
    }

    pub fn from_cron_dow(dow: u16) -> DomainResult<Self> {
        // cron: 0/7=Sun, 1=Mon, ..., 6=Sat
        match dow % 7 {
            0 => Ok(Weekday::Sun),
            1 => Ok(Weekday::Mon),
            2 => Ok(Weekday::Tue),
            3 => Ok(Weekday::Wed),
            4 => Ok(Weekday::Thu),
            5 => Ok(Weekday::Fri),
            6 => Ok(Weekday::Sat),
            _ => Err(DomainError::invalid("weekday", "out of range")),
        }
    }

    /// From Unix timestamp (UTC), using civil day calculation.
    pub fn from_timestamp(ts: Timestamp) -> Self {
        // 1970-01-01 was Thursday. day_index is days since epoch.
        let days = ts.day_index();
        let idx = (days.rem_euclid(7)) as u8; // 0=Thu,1=Fri,2=Sat,3=Sun,4=Mon,5=Tue,6=Wed
        match idx {
            0 => Weekday::Thu,
            1 => Weekday::Fri,
            2 => Weekday::Sat,
            3 => Weekday::Sun,
            4 => Weekday::Mon,
            5 => Weekday::Tue,
            6 => Weekday::Wed,
            _ => Weekday::Thu,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Weekday::Mon => "Mon",
            Weekday::Tue => "Tue",
            Weekday::Wed => "Wed",
            Weekday::Thu => "Thu",
            Weekday::Fri => "Fri",
            Weekday::Sat => "Sat",
            Weekday::Sun => "Sun",
        }
    }
}

impl fmt::Display for Weekday {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

use std::fmt;

/// A daily time window in UTC, expressed as minutes since midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusinessHours {
    start_minute: u16, // inclusive, 0..=1439
    end_minute: u16,   // exclusive, 1..=1440, must be > start_minute
}

impl BusinessHours {
    pub fn new(start_hour: u8, start_min: u8, end_hour: u8, end_min: u8) -> DomainResult<Self> {
        let start = hour_min_to_minute(start_hour, start_min, "business_hours.start")?;
        let end = hour_min_to_minute(end_hour, end_min, "business_hours.end")?;
        if end <= start {
            return Err(DomainError::invalid(
                "business_hours",
                "end must be after start",
            ));
        }
        Ok(Self {
            start_minute: start,
            end_minute: end,
        })
    }

    pub fn all_day() -> Self {
        Self {
            start_minute: 0,
            end_minute: 1440,
        }
    }

    pub fn start_minute(&self) -> u16 {
        self.start_minute
    }

    pub fn end_minute(&self) -> u16 {
        self.end_minute
    }

    pub fn contains_minute(&self, minute_of_day: u16) -> bool {
        minute_of_day >= self.start_minute && minute_of_day < self.end_minute
    }

    pub fn contains_timestamp(&self, ts: Timestamp) -> bool {
        self.contains_minute(minute_of_day(ts))
    }
}

fn hour_min_to_minute(hour: u8, min: u8, field: &str) -> DomainResult<u16> {
    if hour > 23 {
        return Err(DomainError::invalid(field, "hour must be 0..=23"));
    }
    if min > 59 {
        return Err(DomainError::invalid(field, "minute must be 0..=59"));
    }
    Ok(u16::from(hour) * 60 + u16::from(min))
}

fn minute_of_day(ts: Timestamp) -> u16 {
    let ms = ts.millis().rem_euclid(86_400_000);
    (ms / 60_000) as u16
}

/// Calendar window: allowed weekdays and daily business hours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarWindow {
    allowed_days: BTreeSet<Weekday>,
    hours: BusinessHours,
}

use std::collections::BTreeSet;

impl CalendarWindow {
    pub fn new(allowed_days: impl IntoIterator<Item = Weekday>, hours: BusinessHours) -> DomainResult<Self> {
        let allowed_days: BTreeSet<Weekday> = allowed_days.into_iter().collect();
        if allowed_days.is_empty() {
            return Err(DomainError::invalid(
                "calendar_window.allowed_days",
                "must not be empty",
            ));
        }
        Ok(Self { allowed_days, hours })
    }

    pub fn weekdays(hours: BusinessHours) -> DomainResult<Self> {
        Self::new(
            [
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
            hours,
        )
    }

    pub fn always() -> Self {
        Self {
            allowed_days: Weekday::all().into_iter().collect(),
            hours: BusinessHours::all_day(),
        }
    }

    pub fn allowed_days(&self) -> &BTreeSet<Weekday> {
        &self.allowed_days
    }

    pub fn hours(&self) -> &BusinessHours {
        &self.hours
    }

    pub fn allows(&self, ts: Timestamp) -> bool {
        let day = Weekday::from_timestamp(ts);
        self.allowed_days.contains(&day) && self.hours.contains_timestamp(ts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn weekday_from_timestamp_epoch_thursday() {
        assert_eq!(Weekday::from_timestamp(ts(0)), Weekday::Thu);
        assert_eq!(Weekday::from_timestamp(ts(86_400_000)), Weekday::Fri);
    }

    #[test]
    fn business_hours_validation() {
        assert!(BusinessHours::new(9, 0, 17, 0).is_ok());
        assert!(BusinessHours::new(17, 0, 9, 0).is_err());
        assert!(BusinessHours::new(24, 0, 1, 0).is_err());
    }

    #[test]
    fn calendar_window_allows() {
        let cal = CalendarWindow::weekdays(BusinessHours::new(9, 0, 17, 0).unwrap()).unwrap();
        // 2024-01-01 10:00:00 UTC is a Monday
        let mon_10 = Timestamp::from_millis(1_704_103_200_000);
        assert_eq!(Weekday::from_timestamp(mon_10), Weekday::Mon);
        assert!(cal.allows(mon_10));
        let mon_08 = Timestamp::from_millis(1_704_096_000_000);
        assert!(!cal.allows(mon_08));
        // 2024-01-06 10:00:00 UTC is a Saturday
        let sat_10 = Timestamp::from_millis(1_704_535_200_000);
        assert_eq!(Weekday::from_timestamp(sat_10), Weekday::Sat);
        assert!(!cal.allows(sat_10));
    }
}
