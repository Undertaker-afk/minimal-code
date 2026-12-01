//! Address normalization and validation.
//!
//! Supports strict postal-code validation for DE, AT, CH, FR, NL, US, GB.
//! Normalization is deterministic and does not consult external services.

use depot_core::{DomainError, DomainResult};
use std::fmt;
use std::str::FromStr;

/// ISO-like country codes supported by the shipping domain.
///
/// Only countries with explicit postal-code rules are modeled as dedicated
/// variants; this keeps validation precise and avoids silently accepting bad
/// formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CountryCode {
    /// Germany
    DE,
    /// Austria
    AT,
    /// Switzerland
    CH,
    /// France
    FR,
    /// Netherlands
    NL,
    /// United States
    US,
    /// United Kingdom
    GB,
}

impl CountryCode {
    /// Returns the canonical two-letter code.
    pub fn as_str(self) -> &'static str {
        match self {
            CountryCode::DE => "DE",
            CountryCode::AT => "AT",
            CountryCode::CH => "CH",
            CountryCode::FR => "FR",
            CountryCode::NL => "NL",
            CountryCode::US => "US",
            CountryCode::GB => "GB",
        }
    }

    /// Returns a human-readable country name.
    pub fn name(self) -> &'static str {
        match self {
            CountryCode::DE => "Germany",
            CountryCode::AT => "Austria",
            CountryCode::CH => "Switzerland",
            CountryCode::FR => "France",
            CountryCode::NL => "Netherlands",
            CountryCode::US => "United States",
            CountryCode::GB => "United Kingdom",
        }
    }

    /// Whether this country uses postal codes in the shipping domain.
    pub fn requires_postal_code(self) -> bool {
        true
    }

    /// Parse a country code case-insensitively, accepting common names.
    pub fn parse(input: &str) -> DomainResult<Self> {
        let normalized = input.trim().to_ascii_uppercase();
        match normalized.as_str() {
            "DE" | "DEU" | "GERMANY" | "DEUTSCHLAND" => Ok(CountryCode::DE),
            "AT" | "AUT" | "AUSTRIA" | "ÖSTERREICH" | "OSTERREICH" => Ok(CountryCode::AT),
            "CH" | "CHE" | "SWITZERLAND" | "SCHWEIZ" | "SUISSE" => Ok(CountryCode::CH),
            "FR" | "FRA" | "FRANCE" => Ok(CountryCode::FR),
            "NL" | "NLD" | "NETHERLANDS" | "THE NETHERLANDS" | "NEDERLAND" => {
                Ok(CountryCode::NL)
            }
            "US" | "USA" | "UNITED STATES" | "UNITED STATES OF AMERICA" => Ok(CountryCode::US),
            "GB" | "GBR" | "UK" | "UNITED KINGDOM" | "GREAT BRITAIN" => Ok(CountryCode::GB),
            _ => Err(DomainError::invalid(
                "country",
                format!("unsupported country code {input:?}"),
            )),
        }
    }

    /// All supported country codes in stable order.
    pub fn all() -> &'static [CountryCode] {
        &[
            CountryCode::DE,
            CountryCode::AT,
            CountryCode::CH,
            CountryCode::FR,
            CountryCode::NL,
            CountryCode::US,
            CountryCode::GB,
        ]
    }
}

impl fmt::Display for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CountryCode {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        CountryCode::parse(s)
    }
}

/// Postal-code validation failure details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostalCodeError {
    /// Country whose rule failed.
    pub country: CountryCode,
    /// The normalized postal code that was checked.
    pub postal_code: String,
    /// Human-readable reason.
    pub reason: String,
}

impl PostalCodeError {
    fn new(country: CountryCode, postal_code: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            country,
            postal_code: postal_code.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for PostalCodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid postal code {:?} for {}: {}",
            self.postal_code, self.country, self.reason
        )
    }
}

impl std::error::Error for PostalCodeError {}

impl From<PostalCodeError> for DomainError {
    fn from(value: PostalCodeError) -> Self {
        DomainError::invalid("postal_code", value.to_string())
    }
}

/// A normalized postal address suitable for shipping label generation and rating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// Recipient or company name.
    pub name: String,
    /// Primary street line.
    pub line1: String,
    /// Optional secondary line (apartment, suite, c/o).
    pub line2: Option<String>,
    /// City / locality.
    pub city: String,
    /// State, province, or region where applicable.
    pub region: Option<String>,
    /// Postal/ZIP code in normalized form.
    pub postal_code: String,
    /// Destination country.
    pub country: CountryCode,
}

impl Address {
    /// Creates, normalizes, and validates an address.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        line1: impl Into<String>,
        line2: Option<String>,
        city: impl Into<String>,
        region: Option<String>,
        postal_code: impl Into<String>,
        country: CountryCode,
    ) -> DomainResult<Self> {
        let addr = Self {
            name: normalize_text(&name.into()),
            line1: normalize_text(&line1.into()),
            line2: normalize_optional(line2),
            city: normalize_text(&city.into()),
            region: normalize_optional(region),
            postal_code: normalize_postal_code(&postal_code.into(), country),
            country,
        };
        addr.validate()?;
        Ok(addr)
    }

    /// Validates address fields and country-specific postal format.
    pub fn validate(&self) -> DomainResult<()> {
        validate_required_text("name", &self.name, 120)?;
        validate_required_text("line1", &self.line1, 120)?;
        if let Some(line2) = &self.line2 {
            validate_required_text("line2", line2, 120)?;
        }
        validate_required_text("city", &self.city, 80)?;
        if let Some(region) = &self.region {
            validate_required_text("region", region, 80)?;
        }
        validate_postal_code(&self.postal_code, self.country)?;
        Ok(())
    }

    /// Returns a single-line compact representation useful for logs.
    pub fn single_line(&self) -> String {
        let mut parts = Vec::with_capacity(6);
        parts.push(self.name.clone());
        parts.push(self.line1.clone());
        if let Some(line2) = &self.line2 {
            parts.push(line2.clone());
        }
        parts.push(format!("{} {}", self.postal_code, self.city));
        if let Some(region) = &self.region {
            parts.push(region.clone());
        }
        parts.push(self.country.name().to_string());
        parts.join(", ")
    }

    /// Returns address lines formatted for labels.
    pub fn label_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(6);
        lines.push(self.name.clone());
        lines.push(self.line1.clone());
        if let Some(line2) = &self.line2 {
            lines.push(line2.clone());
        }
        let city_line = match &self.region {
            Some(region) if !region.is_empty() => {
                format!("{} {} {}", self.postal_code, self.city, region)
            }
            _ => format!("{} {}", self.postal_code, self.city),
        };
        lines.push(city_line);
        lines.push(self.country.name().to_ascii_uppercase());
        lines
    }
}

/// Normalizes free-form text: trims and collapses internal whitespace.
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn normalize_optional(input: Option<String>) -> Option<String> {
    input.and_then(|v| {
        let n = normalize_text(&v);
        if n.is_empty() {
            None
        } else {
            Some(n)
        }
    })
}

fn validate_required_text(field: &str, value: &str, max_len: usize) -> DomainResult<()> {
    if value.trim().is_empty() {
        return Err(DomainError::invalid(field, "must not be empty"));
    }
    if value.chars().count() > max_len {
        return Err(DomainError::invalid(
            field,
            format!("must be at most {max_len} characters"),
        ));
    }
    Ok(())
}

/// Normalizes a postal code for the given country.
///
/// Normalization is format-aware: spaces and separators are removed where the
/// canonical form is compact, while UK postcodes are uppercased and spaced as
/// `OUTWARD INWARD`.
pub fn normalize_postal_code(input: &str, country: CountryCode) -> String {
    let trimmed = input.trim();
    match country {
        CountryCode::DE | CountryCode::AT | CountryCode::CH | CountryCode::FR => {
            trimmed.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()
        }
        CountryCode::US => {
            let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() == 9 {
                format!("{}-{}", &digits[0..5], &digits[5..9])
            } else {
                digits
            }
        }
        CountryCode::NL => {
            let compact: String = trimmed
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            let upper = compact.to_ascii_uppercase();
            if upper.len() == 6 {
                format!("{} {}", &upper[0..4], &upper[4..6])
            } else {
                upper
            }
        }
        CountryCode::GB => normalize_uk_postcode(trimmed),
    }
}

fn normalize_uk_postcode(input: &str) -> String {
    let compact: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if compact.len() < 5 || compact.len() > 7 {
        return compact;
    }
    let split = compact.len() - 3;
    format!("{} {}", &compact[..split], &compact[split..])
}

/// Validates a postal code against country-specific rules.
pub fn validate_postal_code(postal_code: &str, country: CountryCode) -> DomainResult<()> {
    let normalized = normalize_postal_code(postal_code, country);
    let valid = match country {
        CountryCode::DE => is_five_digits(&normalized),
        CountryCode::AT => is_four_digits(&normalized),
        CountryCode::CH => is_four_digits(&normalized),
        CountryCode::FR => is_five_digits(&normalized),
        CountryCode::US => is_us_zip(&normalized),
        CountryCode::NL => is_nl_postcode(&normalized),
        CountryCode::GB => is_gb_postcode(&normalized),
    };
    if valid {
        Ok(())
    } else {
        let reason = match country {
            CountryCode::DE => "expected 5 digits",
            CountryCode::AT => "expected 4 digits",
            CountryCode::CH => "expected 4 digits",
            CountryCode::FR => "expected 5 digits",
            CountryCode::US => "expected ZIP 12345 or ZIP+4 12345-6789",
            CountryCode::NL => "expected format 1234 AB",
            CountryCode::GB => "expected UK postcode like SW1A 1AA",
        };
        Err(PostalCodeError::new(country, normalized, reason).into())
    }
}

fn is_four_digits(s: &str) -> bool {
    s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_five_digits(s: &str) -> bool {
    s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_us_zip(s: &str) -> bool {
    if is_five_digits(s) {
        return true;
    }
    if s.len() == 9 && s.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if s.len() == 10 {
        let bytes = s.as_bytes();
        return bytes[0..5].iter().all(|b| b.is_ascii_digit())
            && bytes[5] == b'-'
            && bytes[6..10].iter().all(|b| b.is_ascii_digit());
    }
    false
}

fn is_nl_postcode(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 7 {
        return false;
    }
    let digits_ok = bytes[0..4].iter().all(|b| b.is_ascii_digit()) && bytes[0] != b'0';
    let letters_ok = bytes[4] == b' '
        && bytes[5].is_ascii_uppercase()
        && bytes[6].is_ascii_uppercase()
        && !matches!((bytes[5], bytes[6]), (b'S', b'A') | (b'S', b'D') | (b'S', b'S'));
    digits_ok && letters_ok
}

fn is_gb_postcode(s: &str) -> bool {
    // Accept canonical spaced form; validate against a practical UK postcode pattern.
    let parts: Vec<&str> = s.split(' ').collect();
    if parts.len() != 2 {
        return false;
    }
    let outward = parts[0];
    let inward = parts[1];
    let out_len = outward.len();
    if !(2..=4).contains(&out_len) || inward.len() != 3 {
        return false;
    }
    let out_ok = outward.chars().all(|c| c.is_ascii_alphanumeric())
        && outward.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    let in_chars: Vec<char> = inward.chars().collect();
    let in_ok = in_chars[0].is_ascii_digit()
        && in_chars[1].is_ascii_alphabetic()
        && in_chars[2].is_ascii_alphabetic()
        && !matches!(in_chars[1], 'C' | 'I' | 'K' | 'M' | 'O' | 'V')
        && !matches!(in_chars[2], 'C' | 'I' | 'K' | 'M' | 'O' | 'V');
    out_ok && in_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn country_parse_accepts_names_and_codes() {
        assert_eq!(CountryCode::parse("de").unwrap(), CountryCode::DE);
        assert_eq!(CountryCode::parse("Germany").unwrap(), CountryCode::DE);
        assert_eq!(CountryCode::parse("uk").unwrap(), CountryCode::GB);
        assert_eq!(CountryCode::parse("United States").unwrap(), CountryCode::US);
        assert!(CountryCode::parse("ES").is_err());
    }

    #[test]
    fn normalize_text_collapses_whitespace() {
        assert_eq!(normalize_text("  Main \n Street  12 "), "Main Street 12");
    }

    #[test]
    fn postal_normalization_by_country() {
        assert_eq!(normalize_postal_code(" 10115 ", CountryCode::DE), "10115");
        assert_eq!(normalize_postal_code("1234ab", CountryCode::NL), "1234 AB");
        assert_eq!(normalize_postal_code("sw1a1aa", CountryCode::GB), "SW1A 1AA");
        assert_eq!(normalize_postal_code("12345-6789", CountryCode::US), "12345-6789");
    }

    #[test]
    fn postal_validation_rules() {
        validate_postal_code("10115", CountryCode::DE).unwrap();
        validate_postal_code("1234 AB", CountryCode::NL).unwrap();
        validate_postal_code("SW1A 1AA", CountryCode::GB).unwrap();
        validate_postal_code("75001", CountryCode::FR).unwrap();
        assert!(validate_postal_code("0123 AB", CountryCode::NL).is_err());
        assert!(validate_postal_code("1234", CountryCode::DE).is_err());
    }

    #[test]
    fn address_new_normalizes_and_validates() {
        let addr = Address::new(
            "  Depot GmbH ",
            " Hauptstr.  1 ",
            Some("  Hinterhof ".to_string()),
            " Berlin ",
            Some(" BE ".to_string()),
            "10115",
            CountryCode::DE,
        )
        .unwrap();
        assert_eq!(addr.name, "Depot GmbH");
        assert_eq!(addr.line2.as_deref(), Some("Hinterhof"));
        assert_eq!(addr.postal_code, "10115");
        assert_eq!(addr.label_lines().last().unwrap(), "GERMANY");
    }

    #[test]
    fn address_rejects_bad_postal_code() {
        let err = Address::new(
            "A",
            "B",
            None,
            "Paris",
            None,
            "7500",
            CountryCode::FR,
        )
        .unwrap_err();
        assert_eq!(err.code(), "invalid");
    }
}
