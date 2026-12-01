use crate::error::{DomainError, DomainResult};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Currency {
    Eur,
    Usd,
    Gbp,
    Chf,
}

impl Currency {
    pub fn code(self) -> &'static str {
        match self {
            Currency::Eur => "EUR",
            Currency::Usd => "USD",
            Currency::Gbp => "GBP",
            Currency::Chf => "CHF",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Currency> {
        match s.trim().to_ascii_uppercase().as_str() {
            "EUR" => Ok(Currency::Eur),
            "USD" => Ok(Currency::Usd),
            "GBP" => Ok(Currency::Gbp),
            "CHF" => Ok(Currency::Chf),
            other => Err(DomainError::invalid("currency", format!("unknown currency {other:?}"))),
        }
    }
}

/// An amount in minor units (cents) of a currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    pub minor: i64,
    pub currency: Currency,
}

impl Money {
    pub const fn new(minor: i64, currency: Currency) -> Self {
        Money { minor, currency }
    }
    pub const fn zero(currency: Currency) -> Self {
        Money { minor: 0, currency }
    }
    pub fn eur(minor: i64) -> Self {
        Money::new(minor, Currency::Eur)
    }
    pub fn is_negative(self) -> bool {
        self.minor < 0
    }
    pub fn is_zero(self) -> bool {
        self.minor == 0
    }
    fn same(self, o: Money) -> DomainResult<()> {
        if self.currency != o.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: o.currency.code().into(),
            });
        }
        Ok(())
    }
    pub fn checked_add(self, o: Money) -> DomainResult<Money> {
        self.same(o)?;
        Ok(Money::new(self.minor + o.minor, self.currency))
    }
    pub fn checked_sub(self, o: Money) -> DomainResult<Money> {
        self.same(o)?;
        Ok(Money::new(self.minor - o.minor, self.currency))
    }
    pub fn times(self, qty: i64) -> Money {
        Money::new(self.minor * qty, self.currency)
    }
    /// Multiply by basis points (1/100 of a percent), rounding half away from zero.
    pub fn apply_bps(self, bps: i64) -> Money {
        let raw = self.minor as i128 * bps as i128;
        let q = raw / 10_000;
        let r = raw % 10_000;
        let adj = if r.abs() * 2 >= 10_000 { raw.signum() } else { 0 };
        Money::new((q + adj) as i64, self.currency)
    }
    pub fn max(self, o: Money) -> Money {
        if o.minor > self.minor { o } else { self }
    }
    pub fn min(self, o: Money) -> Money {
        if o.minor < self.minor { o } else { self }
    }
    /// Sum a list of amounts that must all share `currency`.
    pub fn sum<I: IntoIterator<Item = Money>>(currency: Currency, items: I) -> DomainResult<Money> {
        items.into_iter().try_fold(Money::zero(currency), |acc, m| acc.checked_add(m))
    }
    /// Parse "12.34" style decimal into minor units.
    pub fn parse_decimal(s: &str, currency: Currency) -> DomainResult<Money> {
        let t = s.trim();
        let (neg, t) = match t.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, t),
        };
        let (whole, frac) = match t.split_once('.') {
            Some((w, f)) => (w, f),
            None => (t, ""),
        };
        if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) || frac.len() > 2 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DomainError::invalid("amount", format!("not a decimal amount: {s:?}")));
        }
        let w: i64 = whole.parse().map_err(|_| DomainError::invalid("amount", "overflow"))?;
        let f: i64 = if frac.is_empty() { 0 } else { format!("{frac:0<2}").parse().unwrap_or(0) };
        let v = w * 100 + f;
        Ok(Money::new(if neg { -v } else { v }, currency))
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.minor < 0 { "-" } else { "" };
        let a = self.minor.unsigned_abs();
        write!(f, "{sign}{}.{:02} {}", a / 100, a % 100, self.currency.code())
    }
}
