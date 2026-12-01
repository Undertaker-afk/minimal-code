//! Shipping label rendering and deterministic tracking-number generation.
//!
//! Tracking numbers are deterministic given a carrier code, shipment ID, and a
//! sequence salt. A simple Luhn-mod10 check digit is appended for basic
//! integrity.

use crate::address::Address;
use crate::carrier::CarrierServiceLevel;
use depot_core::{DomainError, DomainResult, ShipmentId, Timestamp};
use std::fmt;

/// Supported label output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelFormat {
    /// Plain-text label suitable for tests/logs/thermal-printer emulation.
    Text,
}

/// A deterministic tracking number with check digit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrackingNumber {
    value: String,
}

impl TrackingNumber {
    /// Creates a tracking number from an already-validated value.
    pub fn parse(value: impl Into<String>) -> DomainResult<Self> {
        let value = value.into().trim().to_ascii_uppercase();
        if value.len() < 8 || value.len() > 40 {
            return Err(DomainError::invalid("tracking_number", "length must be 8..=40"));
        }
        if !value.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(DomainError::invalid("tracking_number", "must be alphanumeric"));
        }
        if !verify_check_digit(&value) {
            return Err(DomainError::invalid("tracking_number", "invalid check digit"));
        }
        Ok(Self { value })
    }

    /// Generates a deterministic tracking number.
    ///
    /// Inputs: carrier code, shipment ID, and sequence counter. The same inputs
    /// always produce the same tracking number.
    pub fn generate(carrier_code: &str, shipment_id: &ShipmentId, sequence: u64) -> DomainResult<Self> {
        let carrier = sanitize_alpha_num(carrier_code);
        if carrier.is_empty() {
            return Err(DomainError::invalid("carrier_code", "must contain alphanumerics"));
        }
        let ship = sanitize_alpha_num(shipment_id.as_str());
        if ship.is_empty() {
            return Err(DomainError::invalid("shipment_id", "must contain alphanumerics"));
        }
        let prefix = carrier.chars().take(4).collect::<String>();
        let ship_part = ship.chars().take(12).collect::<String>();
        let seq_part = format!("{sequence:08}");
        let body = format!("{prefix}{ship_part}{seq_part}");
        let body = body.chars().take(30).collect::<String>();
        let check = luhn_mod10_check_digit(&body);
        Ok(Self {
            value: format!("{body}{check}"),
        })
    }

    /// Returns the tracking number string.
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// Check digit as char.
    pub fn check_digit(&self) -> char {
        self.value.chars().last().unwrap_or('0')
    }
}

impl fmt::Display for TrackingNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.value)
    }
}

/// A rendered shipping label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// Tracking number.
    pub tracking_number: TrackingNumber,
    /// Carrier code.
    pub carrier_code: String,
    /// Service level.
    pub service: CarrierServiceLevel,
    /// Sender address.
    pub from: Address,
    /// Recipient address.
    pub to: Address,
    /// Shipment timestamp.
    pub created_at: Timestamp,
    /// Output format.
    pub format: LabelFormat,
    /// Rendered text.
    pub content: String,
}

impl Label {
    /// Renders a plain-text label.
    #[allow(clippy::too_many_arguments)]
    pub fn render_text(
        tracking_number: TrackingNumber,
        carrier_code: impl Into<String>,
        service: CarrierServiceLevel,
        from: Address,
        to: Address,
        created_at: Timestamp,
        weight_grams: u32,
        reference: Option<&str>,
    ) -> DomainResult<Self> {
        let carrier_code = carrier_code.into();
        if carrier_code.trim().is_empty() {
            return Err(DomainError::invalid("carrier_code", "must not be empty"));
        }
        if weight_grams == 0 {
            return Err(DomainError::invalid("weight_grams", "must be > 0"));
        }
        let mut lines = Vec::new();
        lines.push("=== DEPOT SHIPPING LABEL ===".to_string());
        lines.push(format!("Carrier: {}  Service: {}", carrier_code.to_ascii_uppercase(), service.code()));
        lines.push(format!("Tracking: {}", tracking_number));
        if let Some(r) = reference {
            if !r.trim().is_empty() {
                lines.push(format!("Reference: {}", r.trim()));
            }
        }
        lines.push(format!("Created: {}", created_at.millis()));
        lines.push(format!("Weight: {} g", weight_grams));
        lines.push("".to_string());
        lines.push("FROM:".to_string());
        for l in from.label_lines() {
            lines.push(format!("  {l}"));
        }
        lines.push("".to_string());
        lines.push("TO:".to_string());
        for l in to.label_lines() {
            lines.push(format!("  {l}"));
        }
        lines.push("".to_string());
        lines.push(format!("TRACKING-BARCODE: *{}*", tracking_number));
        lines.push("=== END LABEL ===".to_string());
        let content = lines.join("\n");

        Ok(Self {
            tracking_number,
            carrier_code,
            service,
            from,
            to,
            created_at,
            format: LabelFormat::Text,
            content,
        })
    }
}

fn sanitize_alpha_num(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Computes a Luhn-mod10 check digit over alphanumeric input.
///
/// Digits use their numeric value; letters use `10 + (A..Z index)` then the
/// Luhn doubling rule is applied to decimal digits of that value.
fn luhn_mod10_check_digit(body: &str) -> char {
    let mut digits: Vec<u32> = Vec::new();
    for ch in body.chars() {
        if let Some(d) = ch.to_digit(10) {
            digits.push(d);
        } else if ch.is_ascii_alphabetic() {
            let v = (ch.to_ascii_uppercase() as u32 - 'A' as u32) + 10;
            digits.push(v / 10);
            digits.push(v % 10);
        }
    }
    let mut sum = 0u32;
    let mut double = true;
    for d in digits.iter().rev() {
        let mut val = *d;
        if double {
            val *= 2;
            if val > 9 {
                val -= 9;
            }
        }
        sum += val;
        double = !double;
    }
    let check = (10 - (sum % 10)) % 10;
    char::from_digit(check, 10).unwrap_or('0')
}

fn verify_check_digit(value: &str) -> bool {
    if value.len() < 2 {
        return false;
    }
    let (body, check) = value.split_at(value.len() - 1);
    let Some(expected) = check.chars().next() else { return false };
    luhn_mod10_check_digit(body) == expected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::{Address, CountryCode};

    fn addr() -> Address {
        Address::new("Depot", "Main 1", None, "Berlin", None, "10115", CountryCode::DE).unwrap()
    }

    #[test]
    fn tracking_number_is_deterministic() {
        let id = ShipmentId::new("SHP-000123");
        let a = TrackingNumber::generate("DHL", &id, 42).unwrap();
        let b = TrackingNumber::generate("DHL", &id, 42).unwrap();
        assert_eq!(a, b);
        assert!(TrackingNumber::parse(a.as_str()).is_ok());
    }

    #[test]
    fn tracking_number_changes_with_inputs() {
        let id = ShipmentId::new("SHP-000123");
        let a = TrackingNumber::generate("DHL", &id, 1).unwrap();
        let b = TrackingNumber::generate("UPS", &id, 1).unwrap();
        let c = TrackingNumber::generate("DHL", &id, 2).unwrap();
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn label_render_contains_addresses_and_tracking() {
        let id = ShipmentId::new("SHP-1");
        let tn = TrackingNumber::generate("DHL", &id, 1).unwrap();
        let label = Label::render_text(
            tn.clone(),
            "DHL",
            CarrierServiceLevel::Standard,
            addr(),
            addr(),
            Timestamp::from_millis(10),
            1200,
            Some("ORDER-1"),
        )
        .unwrap();
        assert!(label.content.contains("DEPOT SHIPPING LABEL"));
        assert!(label.content.contains(tn.as_str()));
        assert!(label.content.contains("FROM:"));
        assert!(label.content.contains("TO:"));
    }
}
