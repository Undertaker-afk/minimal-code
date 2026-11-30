//! 5-field cron expression parser and scheduler.
//!
//! Field order: `minute hour day-of-month month day-of-week`.
//! Supported syntax per field: `*`, single value, `A-B` range, `*/S`,
//! `A-B/S`, comma-separated lists, and month/weekday names (`JAN..DEC`,
//! `MON..SUN`, case-insensitive). Day-of-week uses `0-6` where `0` is Sunday;
//! `7` is accepted as Sunday for compatibility.

use depot_core::{DomainError, DomainResult, Timestamp};
use std::fmt;

/// A parsed 5-field cron expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpr {
    minute: CronField,
    hour: CronField,
    dom: CronField,
    month: CronField,
    dow: CronField,
    original: String,
}

/// One cron field as a set of allowed integer values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronField {
    values: Vec<u16>,
    min: u16,
    max: u16,
    wildcard: bool,
}

impl CronField {
    /// Returns the allowed values in ascending order.
    pub fn values(&self) -> &[u16] {
        &self.values
    }

    /// Returns true when the field was written as `*` or equivalent full range.
    pub fn is_wildcard(&self) -> bool {
        self.wildcard
    }

    /// Returns true if `value` matches this field.
    pub fn matches(&self, value: u16) -> bool {
        self.values.binary_search(&value).is_ok()
    }

    fn full(min: u16, max: u16, wildcard: bool) -> Self {
        Self {
            values: (min..=max).collect(),
            min,
            max,
            wildcard,
        }
    }
}

impl fmt::Display for CronField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.wildcard {
            return write!(f, "*");
        }
        let mut parts: Vec<String> = Vec::new();
        let mut i = 0;
        while i < self.values.len() {
            let start = self.values[i];
            let mut end = start;
            i += 1;
            while i < self.values.len() && self.values[i] == end + 1 {
                end = self.values[i];
                i += 1;
            }
            if start == end {
                parts.push(start.to_string());
            } else if end == start + 1 {
                parts.push(start.to_string());
                parts.push(end.to_string());
            } else {
                parts.push(format!("{start}-{end}"));
            }
        }
        write!(f, "{}", parts.join(","))
    }
}

/// Parse error for cron expressions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronParseError {
    pub field: &'static str,
    pub token: String,
    pub reason: String,
}

impl CronParseError {
    fn new(field: &'static str, token: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            field,
            token: token.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for CronParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid cron {} field {:?}: {}",
            self.field, self.token, self.reason
        )
    }
}

impl std::error::Error for CronParseError {}

impl From<CronParseError> for DomainError {
    fn from(e: CronParseError) -> Self {
        DomainError::invalid("cron", e.to_string())
    }
}

const MONTH_NAMES: &[(&str, u16)] = &[
    ("JAN", 1),
    ("FEB", 2),
    ("MAR", 3),
    ("APR", 4),
    ("MAY", 5),
    ("JUN", 6),
    ("JUL", 7),
    ("AUG", 8),
    ("SEP", 9),
    ("OCT", 10),
    ("NOV", 11),
    ("DEC", 12),
];

const DOW_NAMES: &[(&str, u16)] = &[
    ("SUN", 0),
    ("MON", 1),
    ("TUE", 2),
    ("WED", 3),
    ("THU", 4),
    ("FRI", 5),
    ("SAT", 6),
];

impl CronExpr {
    /// Parses a 5-field cron expression.
    pub fn parse(expr: &str) -> Result<Self, CronParseError> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(CronParseError::new(
                "expression",
                expr,
                format!("expected 5 fields, got {}", parts.len()),
            ));
        }
        let minute = parse_field("minute", parts[0], 0, 59, &[])?;
        let hour = parse_field("hour", parts[1], 0, 23, &[])?;
        let dom = parse_field("day-of-month", parts[2], 1, 31, &[])?;
        let month = parse_field("month", parts[3], 1, 12, MONTH_NAMES)?;
        let mut dow = parse_field("day-of-week", parts[4], 0, 7, DOW_NAMES)?;
        normalize_dow(&mut dow);
        Ok(Self {
            minute,
            hour,
            dom,
            month,
            dow,
            original: expr.trim().to_string(),
        })
    }

    /// Parses into a `DomainResult` for callers using depot-core errors.
    pub fn parse_domain(expr: &str) -> DomainResult<Self> {
        Self::parse(expr).map_err(Into::into)
    }

    /// Returns the original expression string.
    pub fn as_str(&self) -> &str {
        &self.original
    }

    /// Returns the minute field.
    pub fn minute(&self) -> &CronField {
        &self.minute
    }

    /// Returns the hour field.
    pub fn hour(&self) -> &CronField {
        &self.hour
    }

    /// Returns the day-of-month field.
    pub fn dom(&self) -> &CronField {
        &self.dom
    }

    /// Returns the month field.
    pub fn month(&self) -> &CronField {
        &self.month
    }

    /// Returns the day-of-week field.
    pub fn dow(&self) -> &CronField {
        &self.dow
    }

    /// Returns true when `ts` (UTC) matches this cron expression.
    pub fn matches(&self, ts: Timestamp) -> bool {
        let dt = UtcDateTime::from_timestamp(ts);
        self.matches_dt(&dt)
    }

    fn matches_dt(&self, dt: &UtcDateTime) -> bool {
        self.minute.matches(dt.minute as u16)
            && self.hour.matches(dt.hour as u16)
            && self.month.matches(dt.month as u16)
            && self.matches_dom_dow(dt)
    }

    fn matches_dom_dow(&self, dt: &UtcDateTime) -> bool {
        let dom_match = self.dom.matches(dt.day as u16);
        let dow_match = self.dow.matches(dt.weekday() as u16);
        // Standard cron semantics: if both dom and dow are restricted, either
        // may match; if either is wildcard, the restricted one governs.
        match (self.dom.is_wildcard(), self.dow.is_wildcard()) {
            (true, true) => true,
            (true, false) => dow_match,
            (false, true) => dom_match,
            (false, false) => dom_match || dow_match,
        }
    }

    /// Computes the next fire time strictly after `after` (UTC).
    ///
    /// Returns `None` if no fire time exists within the supported search window
    /// (about 8 years). Well-formed cron expressions should always resolve.
    pub fn next_after(&self, after: Timestamp) -> Option<Timestamp> {
        let start_ms = after.millis().saturating_add(60_000);
        let aligned = start_ms - start_ms.rem_euclid(60_000);
        let mut ts = Timestamp::from_millis(aligned);
        let limit = after.millis().saturating_add(8 * 366 * 24 * 60 * 60 * 1000);
        while ts.millis() <= limit {
            let dt = UtcDateTime::from_timestamp(ts);
            if !self.month.matches(dt.month as u16) {
                ts = next_month_start(&dt);
                continue;
            }
            if !self.matches_dom_dow(&dt) {
                ts = ts.plus_millis(24 * 60 * 60 * 1000);
                ts = start_of_day(ts);
                continue;
            }
            if !self.hour.matches(dt.hour as u16) {
                ts = ts.plus_millis(60 * 60 * 1000);
                ts = start_of_hour(ts);
                continue;
            }
            if !self.minute.matches(dt.minute as u16) {
                ts = ts.plus_millis(60_000);
                ts = start_of_minute(ts);
                continue;
            }
            return Some(ts);
        }
        None
    }

    /// Human-readable description of the cron expression.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        parts.push(format!("minute {}", describe_field(&self.minute)));
        parts.push(format!("hour {}", describe_field(&self.hour)));
        parts.push(format!(
            "day-of-month {}",
            describe_field(&self.dom)
        ));
        parts.push(format!("month {}", describe_month_field(&self.month)));
        parts.push(format!("day-of-week {}", describe_dow_field(&self.dow)));
        let dom_star = self.dom.is_wildcard();
        let dow_star = self.dow.is_wildcard();
        let qualifier = match (dom_star, dow_star) {
            (false, false) => " (either day-of-month or day-of-week matches)",
            _ => "",
        };
        format!("At {}{}.", parts.join(", "), qualifier)
    }
}

impl fmt::Display for CronExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.original)
    }
}

fn normalize_dow(field: &mut CronField) {
    // Accept 7 as Sunday. Normalize to 0-6.
    let mut has_seven = false;
    for v in &mut field.values {
        if *v == 7 {
            *v = 0;
            has_seven = true;
        }
    }
    if has_seven {
        field.values.sort_unstable();
        field.values.dedup();
    }
    field.max = 6;
}

fn parse_field(
    name: &'static str,
    token: &str,
    min: u16,
    max: u16,
    names: &[(&str, u16)],
) -> Result<CronField, CronParseError> {
    let raw = token.trim();
    if raw.is_empty() {
        return Err(CronParseError::new(name, token, "empty field"));
    }
    if raw == "*" {
        return Ok(CronField::full(min, max, true));
    }

    let mut values: Vec<u16> = Vec::new();
    let mut wildcard = false;
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(CronParseError::new(name, token, "empty list element"));
        }
        parse_element(name, token, part, min, max, names, &mut values, &mut wildcard)?;
    }
    values.sort_unstable();
    values.dedup();
    if values.is_empty() {
        return Err(CronParseError::new(name, token, "no values selected"));
    }
    if wildcard && values.len() == (max - min + 1) as usize {
        return Ok(CronField::full(min, max, true));
    }
    Ok(CronField {
        values,
        min,
        max,
        wildcard,
    })
}

fn parse_element(
    name: &'static str,
    token: &str,
    part: &str,
    min: u16,
    max: u16,
    names: &[(&str, u16)],
    out: &mut Vec<u16>,
    wildcard: &mut bool,
) -> Result<(), CronParseError> {
    let (base, step) = match part.split_once('/') {
        Some((b, s)) => {
            let step_v = parse_u16(name, token, s, 1, u16::MAX, names)?;
            if step_v == 0 {
                return Err(CronParseError::new(name, token, "step must be > 0"));
            }
            (b, Some(step_v))
        }
        None => (part, None),
    };

    let (range_start, range_end) = if base == "*" {
        *wildcard = true;
        (min, max)
    } else if let Some((a, b)) = base.split_once('-') {
        let start = parse_u16(name, token, a, min, max, names)?;
        let end = parse_u16(name, token, b, min, max, names)?;
        if start > end {
            return Err(CronParseError::new(
                name,
                token,
                format!("range start {start} > end {end}"),
            ));
        }
        (start, end)
    } else {
        let v = parse_u16(name, token, base, min, max, names)?;
        (v, v)
    };

    if let Some(step_v) = step {
        let mut cur = min;
        while cur <= range_end {
            out.push(cur);
            match cur.checked_add(step_v) {
                Some(next) => cur = next,
                None => break,
            }
        }
    } else {
        for v in range_start..=range_end {
            out.push(v);
        }
    }
    Ok(())
}

fn parse_u16(
    name: &'static str,
    token: &str,
    part: &str,
    min: u16,
    max: u16,
    names: &[(&str, u16)],
) -> Result<u16, CronParseError> {
    let upper = part.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Err(CronParseError::new(name, token, "empty value"));
    }
    if let Some((_, v)) = names.iter().find(|(n, _)| *n == upper) {
        return Ok(*v);
    }
    let v: u16 = upper.parse().map_err(|_| {
        CronParseError::new(name, token, format!("unknown token {part:?}"))
    })?;
    if v < min || v > max {
        return Err(CronParseError::new(
            name,
            token,
            format!("value {v} out of range {min}..={max}"),
        ));
    }
    Ok(v)
}

fn describe_field(field: &CronField) -> String {
    if field.wildcard {
        return "every value".to_string();
    }
    describe_values(&field.values)
}

fn describe_month_field(field: &CronField) -> String {
    if field.wildcard {
        return "every month".to_string();
    }
    let names: Vec<String> = field.values.iter().map(|v| month_name(*v).to_string()).collect();
    format_list(&names)
}

fn describe_dow_field(field: &CronField) -> String {
    if field.wildcard {
        return "every day".to_string();
    }
    let names: Vec<String> = field.values.iter().map(|v| dow_name(*v).to_string()).collect();
    format_list(&names)
}

fn describe_values(values: &[u16]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < values.len() {
        let start = values[i];
        let mut end = start;
        i += 1;
        while i < values.len() && values[i] == end + 1 {
            end = values[i];
            i += 1;
        }
        if start == end {
            parts.push(start.to_string());
        } else {
            parts.push(format!("{start}-{end}"));
        }
    }
    format_list(&parts)
}

fn format_list(parts: &[String]) -> String {
    match parts.len() {
        0 => "none".to_string(),
        1 => parts[0].clone(),
        2 => format!("{} or {}", parts[0], parts[1]),
        _ => {
            let mut s = parts[..parts.len() - 1].join(", ");
            s.push_str(", or ");
            s.push_str(parts.last().unwrap());
            s
        }
    }
}

fn month_name(m: u16) -> &'static str {
    match m {
        1 => "JAN",
        2 => "FEB",
        3 => "MAR",
        4 => "APR",
        5 => "MAY",
        6 => "JUN",
        7 => "JUL",
        8 => "AUG",
        9 => "SEP",
        10 => "OCT",
        11 => "NOV",
        12 => "DEC",
        _ => "?",
    }
}

fn dow_name(d: u16) -> &'static str {
    match d {
        0 => "SUN",
        1 => "MON",
        2 => "TUE",
        3 => "WED",
        4 => "THU",
        5 => "FRI",
        6 => "SAT",
        _ => "?",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UtcDateTime {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
}

impl UtcDateTime {
    fn from_timestamp(ts: Timestamp) -> Self {
        let ms = ts.millis();
        let days = ms.div_euclid(86_400_000);
        let day_ms = ms.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        let hour = (day_ms / 3_600_000) as u8;
        let minute = ((day_ms % 3_600_000) / 60_000) as u8;
        Self {
            year,
            month,
            day,
            hour,
            minute,
        }
    }

    fn to_timestamp(self) -> Timestamp {
        let days = days_from_civil(self.year, self.month, self.day);
        let ms = days * 86_400_000
            + self.hour as i64 * 3_600_000
            + self.minute as i64 * 60_000;
        Timestamp::from_millis(ms)
    }

    fn weekday(self) -> u8 {
        // 1970-01-01 was Thursday (4). Sunday=0.
        let days = days_from_civil(self.year, self.month, self.day);
        let dow = (days + 4).rem_euclid(7);
        dow as u8
    }
}

fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    // Howard Hinnant civil_from_days/days_from_civil algorithm, public domain.
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}

fn start_of_minute(ts: Timestamp) -> Timestamp {
    let ms = ts.millis();
    Timestamp::from_millis(ms - ms.rem_euclid(60_000))
}

fn start_of_hour(ts: Timestamp) -> Timestamp {
    let ms = ts.millis();
    Timestamp::from_millis(ms - ms.rem_euclid(3_600_000))
}

fn start_of_day(ts: Timestamp) -> Timestamp {
    let ms = ts.millis();
    Timestamp::from_millis(ms - ms.rem_euclid(86_400_000))
}

fn next_month_start(dt: &UtcDateTime) -> Timestamp {
    let (year, month) = if dt.month == 12 {
        (dt.year + 1, 1u8)
    } else {
        (dt.year, dt.month + 1)
    };
    UtcDateTime {
        year,
        month,
        day: 1,
        hour: 0,
        minute: 0,
    }
    .to_timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(y: i32, m: u8, d: u8, hh: u8, mm: u8) -> Timestamp {
        UtcDateTime {
            year: y,
            month: m,
            day: d,
            hour: hh,
            minute: mm,
        }
        .to_timestamp()
    }

    #[test]
    fn parse_basic_and_match() {
        let expr = CronExpr::parse("*/15 6 1 JAN MON").unwrap();
        assert!(expr.minute().matches(0));
        assert!(expr.minute().matches(15));
        assert!(!expr.minute().matches(7));
        assert!(expr.month().matches(1));
        assert!(expr.dow().matches(1));
        assert_eq!(expr.as_str(), "*/15 6 1 JAN MON");
    }

    #[test]
    fn parse_names_and_ranges() {
        let expr = CronExpr::parse("0 9-17 * JAN-MAR MON-FRI").unwrap();
        assert!(expr.hour().matches(9));
        assert!(expr.hour().matches(17));
        assert!(!expr.hour().matches(8));
        assert!(expr.month().matches(2));
        assert!(!expr.month().matches(4));
        assert!(expr.dow().matches(5));
        assert!(!expr.dow().matches(6));
    }

    #[test]
    fn next_after_simple() {
        let expr = CronExpr::parse("0 12 * * *").unwrap();
        let n = expr.next_after(ts(2026, 1, 1, 12, 0)).unwrap();
        assert_eq!(n, ts(2026, 1, 2, 12, 0));
    }

    #[test]
    fn next_after_step() {
        let expr = CronExpr::parse("*/10 * * * *").unwrap();
        let n = expr.next_after(ts(2026, 1, 1, 0, 1)).unwrap();
        assert_eq!(n, ts(2026, 1, 1, 0, 10));
    }

    #[test]
    fn describe_has_fields() {
        let expr = CronExpr::parse("5 4 * * SUN").unwrap();
        let d = expr.describe();
        assert!(d.contains("minute"));
        assert!(d.contains("SUN"));
    }

    #[test]
    fn dow_sunday_7_normalized() {
        let expr = CronExpr::parse("0 0 * * 7").unwrap();
        assert!(expr.dow().matches(0));
    }

    #[test]
    fn invalid_field_rejected() {
        assert!(CronExpr::parse("* * * *").is_err());
        assert!(CronExpr::parse("60 * * * *").is_err());
        assert!(CronExpr::parse("* * 0 * *").is_err());
        assert!(CronExpr::parse("* * * FOO *").is_err());
    }
}
