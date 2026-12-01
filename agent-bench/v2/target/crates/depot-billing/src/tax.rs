//! Tax calculation engine.
//!
//! Supports VAT rates by country and product tax class, B2B EU reverse-charge
//! with VAT id validation, inclusive/exclusive prices, and per-line vs
//! per-invoice rounding modes.

use depot_core::{DomainError, DomainResult, Money};
use std::collections::BTreeMap;

/// Product tax classification used to select a VAT rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaxClass {
    /// Standard-rate goods/services.
    Standard,
    /// Reduced-rate goods/services.
    Reduced,
    /// Zero-rated goods/services.
    Zero,
    /// Exempt goods/services (no VAT charged).
    Exempt,
}

impl TaxClass {
    /// Parse a tax class from a case-insensitive label.
    pub fn parse(raw: &str) -> DomainResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standard" => Ok(Self::Standard),
            "reduced" => Ok(Self::Reduced),
            "zero" => Ok(Self::Zero),
            "exempt" => Ok(Self::Exempt),
            other => Err(DomainError::invalid(
                "tax_class",
                format!("unknown tax class {other:?}"),
            )),
        }
    }

    /// Canonical label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Reduced => "reduced",
            Self::Zero => "zero",
            Self::Exempt => "exempt",
        }
    }
}

/// Whether line amounts include tax or tax is added on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriceMode {
    /// Unit prices are net amounts; tax is added.
    Exclusive,
    /// Unit prices already include tax; tax is extracted.
    Inclusive,
}

/// Where rounding is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundingMode {
    /// Round tax on each line independently.
    PerLine,
    /// Compute exact line taxes and round once at invoice total.
    PerInvoice,
}

/// VAT rule for a country/class pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxRule {
    /// ISO-3166 alpha-2 country code, uppercase.
    pub country: String,
    /// Product tax class.
    pub class: TaxClass,
    /// VAT rate in basis points (2000 = 20%).
    pub rate_bps: i64,
    /// Human-readable rule label.
    pub description: String,
}

impl TaxRule {
    /// Creates a validated tax rule.
    pub fn new(
        country: impl Into<String>,
        class: TaxClass,
        rate_bps: i64,
        description: impl Into<String>,
    ) -> DomainResult<Self> {
        let country = normalize_country(&country.into())?;
        if !(0..=10_000).contains(&rate_bps) {
            return Err(DomainError::invalid(
                "rate_bps",
                format!("rate must be 0..=10000, got {rate_bps}"),
            ));
        }
        let description = description.into();
        if description.trim().is_empty() {
            return Err(DomainError::invalid(
                "description",
                "description must not be empty",
            ));
        }
        Ok(Self {
            country,
            class,
            rate_bps,
            description,
        })
    }
}

/// Computed tax for one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxLine {
    /// Net amount before tax.
    pub net: Money,
    /// Tax amount.
    pub tax: Money,
    /// Gross amount (net + tax).
    pub gross: Money,
    /// Applied rate in basis points, 0 for reverse charge/exempt.
    pub rate_bps: i64,
    /// Whether reverse charge was applied.
    pub reverse_charge: bool,
}

/// Computed tax for an invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxComputation {
    /// Per-line computed taxes in input order.
    pub lines: Vec<TaxLine>,
    /// Invoice net total.
    pub net_total: Money,
    /// Invoice tax total.
    pub tax_total: Money,
    /// Invoice gross total.
    pub gross_total: Money,
    /// True when any line used reverse charge.
    pub reverse_charge: bool,
}

/// VAT/tax calculation engine.
#[derive(Debug, Clone, Default)]
pub struct TaxEngine {
    rules: BTreeMap<(String, TaxClass), TaxRule>,
}

impl TaxEngine {
    /// Creates an empty engine.
    pub fn new() -> Self {
        Self {
            rules: BTreeMap::new(),
        }
    }

    /// Registers or replaces a tax rule.
    pub fn register_rule(&mut self, rule: TaxRule) {
        self.rules.insert((rule.country.clone(), rule.class), rule);
    }

    /// Returns the configured rule, if any.
    pub fn rule(&self, country: &str, class: TaxClass) -> Option<&TaxRule> {
        let country = country.trim().to_ascii_uppercase();
        self.rules.get(&(country, class))
    }

    /// Looks up a rule or returns a domain error.
    pub fn require_rule(&self, country: &str, class: TaxClass) -> DomainResult<&TaxRule> {
        let normalized = normalize_country(country)?;
        self.rules
            .get(&(normalized.clone(), class))
            .ok_or_else(|| {
                DomainError::not_found("tax_rule", format!("{normalized}:{}", class.as_str()))
            })
    }

    /// Computes tax for a single line amount.
    ///
    /// `line_amount` is the amount provided by the caller in the selected price
    /// mode. For exclusive mode it is net; for inclusive mode it is gross.
    pub fn compute_line(
        &self,
        country: &str,
        class: TaxClass,
        line_amount: Money,
        price_mode: PriceMode,
        buyer_country: Option<&str>,
        buyer_vat_id: Option<&str>,
    ) -> DomainResult<TaxLine> {
        let seller_country = normalize_country(country)?;
        let reverse = is_reverse_charge(&seller_country, buyer_country, buyer_vat_id)?;
        let rate_bps = if reverse {
            0
        } else {
            self.require_rule(&seller_country, class)?.rate_bps
        };
        compute_line_with_rate(line_amount, rate_bps, price_mode, reverse)
    }

    /// Computes invoice taxes.
    ///
    /// Each input tuple is `(amount, tax_class)`. In per-invoice rounding mode,
    /// exact line taxes are accumulated and rounded once at invoice level; the
    /// rounding delta is applied to the last taxable line so line totals sum to
    /// the invoice total.
    pub fn compute_invoice(
        &self,
        seller_country: &str,
        lines: &[(Money, TaxClass)],
        price_mode: PriceMode,
        rounding: RoundingMode,
        buyer_country: Option<&str>,
        buyer_vat_id: Option<&str>,
    ) -> DomainResult<TaxComputation> {
        if lines.is_empty() {
            return Err(DomainError::invalid("lines", "invoice must have at least one line"));
        }
        let currency = lines[0].0.currency;
        for (amount, _) in lines {
            if amount.currency != currency {
                return Err(DomainError::CurrencyMismatch {
                    left: currency.code().into(),
                    right: amount.currency.code().into(),
                });
            }
        }

        let seller_country = normalize_country(seller_country)?;
        let reverse = is_reverse_charge(&seller_country, buyer_country, buyer_vat_id)?;

        match rounding {
            RoundingMode::PerLine => {
                let mut out = Vec::with_capacity(lines.len());
                for (amount, class) in lines {
                    let rate_bps = if reverse {
                        0
                    } else {
                        self.require_rule(&seller_country, *class)?.rate_bps
                    };
                    out.push(compute_line_with_rate(*amount, rate_bps, price_mode, reverse)?);
                }
                summarize(lines[0].0.currency, out, reverse)
            }
            RoundingMode::PerInvoice => {
                compute_invoice_rounded(seller_country, self, lines, price_mode, reverse)
            }
        }
    }
}

fn compute_invoice_rounded(
    seller_country: String,
    engine: &TaxEngine,
    lines: &[(Money, TaxClass)],
    price_mode: PriceMode,
    reverse: bool,
) -> DomainResult<TaxComputation> {
    let currency = lines[0].0.currency;
    let mut exact_taxes: Vec<i128> = Vec::with_capacity(lines.len());
    let mut rates: Vec<i64> = Vec::with_capacity(lines.len());
    let mut nets: Vec<i64> = Vec::with_capacity(lines.len());
    let mut grosses: Vec<i64> = Vec::with_capacity(lines.len());

    for (amount, class) in lines {
        let rate_bps = if reverse {
            0
        } else {
            engine.require_rule(&seller_country, *class)?.rate_bps
        };
        rates.push(rate_bps);
        let (net, tax_exact, gross) = split_exact(*amount, rate_bps, price_mode)?;
        nets.push(net);
        exact_taxes.push(tax_exact);
        grosses.push(gross);
    }

    let exact_total: i128 = exact_taxes.iter().sum();
    let rounded_total = round_half_away_i128(exact_total, 10_000);
    let mut rounded_lines: Vec<i64> = exact_taxes
        .iter()
        .map(|t| round_half_away_i128(*t, 10_000))
        .collect();
    let delta = rounded_total - rounded_lines.iter().copied().sum::<i64>();
    if let Some(last) = rounded_lines.last_mut() {
        *last += delta;
        if let Some(last_gross) = grosses.last_mut() {
            *last_gross = nets.last().copied().unwrap_or(0) + *last;
        }
    }

    let mut out = Vec::with_capacity(lines.len());
    for i in 0..lines.len() {
        out.push(TaxLine {
            net: Money::new(nets[i], currency),
            tax: Money::new(rounded_lines[i], currency),
            gross: Money::new(nets[i] + rounded_lines[i], currency),
            rate_bps: rates[i],
            reverse_charge: reverse && rates[i] == 0,
        });
    }
    summarize(currency, out, reverse)
}

fn summarize(currency: depot_core::Currency, lines: Vec<TaxLine>, reverse: bool) -> DomainResult<TaxComputation> {
    let net_total = Money::sum(currency, lines.iter().map(|l| l.net))?;
    let tax_total = Money::sum(currency, lines.iter().map(|l| l.tax))?;
    let gross_total = Money::sum(currency, lines.iter().map(|l| l.gross))?;
    Ok(TaxComputation {
        lines,
        net_total,
        tax_total,
        gross_total,
        reverse_charge: reverse,
    })
}

fn compute_line_with_rate(
    amount: Money,
    rate_bps: i64,
    price_mode: PriceMode,
    reverse: bool,
) -> DomainResult<TaxLine> {
    let (net, tax_exact, _gross) = split_exact(amount, rate_bps, price_mode)?;
    let tax = round_half_away_i128(tax_exact, 10_000);
    let gross = net + tax;
    Ok(TaxLine {
        net: Money::new(net, amount.currency),
        tax: Money::new(tax, amount.currency),
        gross: Money::new(gross, amount.currency),
        rate_bps,
        reverse_charge: reverse && rate_bps == 0,
    })
}

/// Returns `(net_minor, exact_tax_scaled_by_10000, gross_minor)`.
fn split_exact(amount: Money, rate_bps: i64, price_mode: PriceMode) -> DomainResult<(i64, i128, i64)> {
    if amount.minor < 0 {
        return Err(DomainError::invalid(
            "amount",
            format!("amount must be non-negative, got {}", amount.minor),
        ));
    }
    if !(0..=10_000).contains(&rate_bps) {
        return Err(DomainError::invalid(
            "rate_bps",
            format!("rate must be 0..=10000, got {rate_bps}"),
        ));
    }
    let minor = amount.minor as i128;
    match price_mode {
        PriceMode::Exclusive => {
            let tax_exact = minor * rate_bps as i128;
            let tax_rounded = round_half_away_i128(tax_exact, 10_000) as i128;
            Ok((amount.minor, tax_exact, (minor + tax_rounded) as i64))
        }
        PriceMode::Inclusive => {
            let denom = 10_000i128 + rate_bps as i128;
            let net_exact = minor * 10_000i128;
            let net_rounded = round_half_away_i128(net_exact, denom);
            let tax_exact = minor * 10_000i128 - net_rounded as i128 * 10_000i128;
            // For inclusive pricing, exact tax in scaled units relative to net*rate is easier
            // to express as (gross - net) in minor, scaled by 10000 for consistency in
            // per-invoice accumulation.
            let tax_scaled = (minor - net_rounded as i128) * 10_000i128;
            let _ = tax_exact;
            Ok((net_rounded, tax_scaled, amount.minor))
        }
    }
}

fn round_half_away_i128(value: i128, denom: i128) -> i64 {
    debug_assert!(denom > 0);
    let q = value / denom;
    let r = value % denom;
    let adj = if r.abs() * 2 >= denom { value.signum() } else { 0 };
    (q + adj) as i64
}

/// Returns true when reverse charge applies: cross-border EU B2B with a VAT id.
///
/// This implementation uses a pragmatic EU-country allowlist and requires a
/// syntactically plausible VAT id. It intentionally does not attempt full VIES
/// validation.
pub fn is_reverse_charge(
    seller_country: &str,
    buyer_country: Option<&str>,
    buyer_vat_id: Option<&str>,
) -> DomainResult<bool> {
    let seller = normalize_country(seller_country)?;
    let Some(buyer_raw) = buyer_country else {
        return Ok(false);
    };
    let buyer = normalize_country(buyer_raw)?;
    if seller == buyer {
        return Ok(false);
    }
    let Some(vat_id) = buyer_vat_id else {
        return Ok(false);
    };
    if vat_id.trim().is_empty() {
        return Ok(false);
    }
    validate_vat_id(vat_id)?;
    Ok(is_eu_country(&seller) && is_eu_country(&buyer))
}

/// Validates a VAT id with basic structural checks.
pub fn validate_vat_id(vat_id: &str) -> DomainResult<String> {
    let normalized: String = vat_id
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '.')
        .collect::<String>()
        .to_ascii_uppercase();
    if normalized.len() < 4 || normalized.len() > 20 {
        return Err(DomainError::invalid(
            "buyer_vat_id",
            "VAT id must be 4..=20 normalized characters",
        ));
    }
    let bytes = normalized.as_bytes();
    let prefix_alpha = bytes[0].is_ascii_alphabetic() && bytes[1].is_ascii_alphabetic();
    if !prefix_alpha {
        return Err(DomainError::invalid(
            "buyer_vat_id",
            "VAT id must start with a two-letter country prefix",
        ));
    }
    if !normalized[2..].chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(DomainError::invalid(
            "buyer_vat_id",
            "VAT id body must be alphanumeric",
        ));
    }
    Ok(normalized)
}

/// Normalizes and validates an ISO-3166 alpha-2 country code.
pub fn normalize_country(country: &str) -> DomainResult<String> {
    let c = country.trim().to_ascii_uppercase();
    if c.len() != 2 || !c.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(DomainError::invalid(
            "country",
            format!("expected ISO alpha-2 country code, got {country:?}"),
        ));
    }
    Ok(c)
}

/// Returns true for a small EU/EEA VAT-area allowlist used by the engine.
pub fn is_eu_country(country: &str) -> bool {
    matches!(
        country,
        "AT" | "BE"
            | "BG"
            | "CY"
            | "CZ"
            | "DE"
            | "DK"
            | "EE"
            | "EL"
            | "ES"
            | "FI"
            | "FR"
            | "GR"
            | "HR"
            | "HU"
            | "IE"
            | "IT"
            | "LT"
            | "LU"
            | "LV"
            | "MT"
            | "NL"
            | "PL"
            | "PT"
            | "RO"
            | "SE"
            | "SI"
            | "SK"
            | "XI"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Currency;

    fn eur(minor: i64) -> Money {
        Money::new(minor, Currency::Eur)
    }

    fn engine_de() -> TaxEngine {
        let mut e = TaxEngine::new();
        e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "DE standard").unwrap());
        e.register_rule(TaxRule::new("DE", TaxClass::Reduced, 700, "DE reduced").unwrap());
        e.register_rule(TaxRule::new("DE", TaxClass::Zero, 0, "DE zero").unwrap());
        e
    }

    #[test]
    fn exclusive_line_tax() {
        let e = engine_de();
        let line = e
            .compute_line("DE", TaxClass::Standard, eur(10_000), PriceMode::Exclusive, None, None)
            .unwrap();
        assert_eq!(line.net, eur(10_000));
        assert_eq!(line.tax, eur(1_900));
        assert_eq!(line.gross, eur(11_900));
    }

    #[test]
    fn inclusive_line_tax() {
        let e = engine_de();
        let line = e
            .compute_line("DE", TaxClass::Standard, eur(11_900), PriceMode::Inclusive, None, None)
            .unwrap();
        assert_eq!(line.gross, eur(11_900));
        assert_eq!(line.net, eur(10_000));
        assert_eq!(line.tax, eur(1_900));
    }

    #[test]
    fn reverse_charge_b2b_eu() {
        let e = engine_de();
        let line = e
            .compute_line(
                "DE",
                TaxClass::Standard,
                eur(10_000),
                PriceMode::Exclusive,
                Some("FR"),
                Some("FR12345678901"),
            )
            .unwrap();
        assert!(line.reverse_charge);
        assert_eq!(line.tax, eur(0));
        assert_eq!(line.gross, eur(10_000));
    }

    #[test]
    fn per_invoice_rounding_distributes_delta() {
        let mut e = TaxEngine::new();
        e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "std").unwrap());
        let lines = vec![(eur(1), TaxClass::Standard), (eur(1), TaxClass::Standard), (eur(1), TaxClass::Standard)];
        let inv = e
            .compute_invoice("DE", &lines, PriceMode::Exclusive, RoundingMode::PerInvoice, None, None)
            .unwrap();
        // exact tax total = 3 * 1900 / 10000 = 0.57 cents => rounds to 1 cent
        assert_eq!(inv.tax_total, eur(1));
        assert_eq!(inv.net_total, eur(3));
        assert_eq!(inv.gross_total, eur(4));
        let sum_tax: i64 = inv.lines.iter().map(|l| l.tax.minor).sum();
        assert_eq!(sum_tax, 1);
    }
}
