//! Carrier zone definitions and country-to-zone mapping.
//!
//! A [`ZoneTable`] maps destination countries to carrier-specific zones. Zones
//! drive base rate selection and transit-time estimation.

use crate::address::CountryCode;
use depot_core::{DomainError, DomainResult};
use std::collections::BTreeMap;
use std::fmt;

/// A shipping zone identifier.
///
/// Zones are carrier-defined; `Domestic` and `International(u8)` cover common
/// cases while keeping ordering stable for rate tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Zone {
    /// Same-country or carrier-defined domestic zone.
    Domestic,
    /// Nearby cross-border zone (e.g. EU neighboring).
    Regional,
    /// International zone number, typically 1..=9.
    International(u8),
}

impl Zone {
    /// Returns a stable label for display and logs.
    pub fn label(self) -> String {
        match self {
            Zone::Domestic => "domestic".to_string(),
            Zone::Regional => "regional".to_string(),
            Zone::International(n) => format!("international-{n}"),
        }
    }

    /// Numeric rank used for selecting rate table rows.
    pub fn rank(self) -> u16 {
        match self {
            Zone::Domestic => 0,
            Zone::Regional => 1,
            Zone::International(n) => 100 + n as u16,
        }
    }
}

impl fmt::Display for Zone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

/// Country-to-zone mapping for a carrier.
///
/// The table also carries an origin country so callers can reason about domestic
/// shipments without special-casing carrier logic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneTable {
    carrier_code: String,
    origin: CountryCode,
    mappings: BTreeMap<CountryCode, Zone>,
    default_zone: Option<Zone>,
}

impl ZoneTable {
    /// Creates an empty zone table for a carrier origin.
    pub fn new(carrier_code: impl Into<String>, origin: CountryCode) -> DomainResult<Self> {
        let carrier_code = carrier_code.into();
        if carrier_code.trim().is_empty() {
            return Err(DomainError::invalid("carrier_code", "must not be empty"));
        }
        Ok(Self {
            carrier_code,
            origin,
            mappings: BTreeMap::new(),
            default_zone: None,
        })
    }

    /// Sets a fallback zone for supported countries not explicitly mapped.
    pub fn with_default_zone(mut self, zone: Zone) -> Self {
        self.default_zone = Some(zone);
        self
    }

    /// Inserts or replaces a mapping.
    pub fn insert(&mut self, country: CountryCode, zone: Zone) {
        self.mappings.insert(country, zone);
    }

    /// Builder-style mapping insert.
    pub fn with_mapping(mut self, country: CountryCode, zone: Zone) -> Self {
        self.insert(country, zone);
        self
    }

    /// Carrier code this table belongs to.
    pub fn carrier_code(&self) -> &str {
        &self.carrier_code
    }

    /// Origin country.
    pub fn origin(&self) -> CountryCode {
        self.origin
    }

    /// Default fallback zone, if configured.
    pub fn default_zone(&self) -> Option<Zone> {
        self.default_zone
    }

    /// Returns the zone for a destination country.
    pub fn zone_for(&self, destination: CountryCode) -> DomainResult<Zone> {
        if destination == self.origin {
            return Ok(self.mappings.get(&destination).copied().unwrap_or(Zone::Domestic));
        }
        if let Some(zone) = self.mappings.get(&destination) {
            return Ok(*zone);
        }
        if let Some(zone) = self.default_zone {
            return Ok(zone);
        }
        Err(DomainError::not_found(
            "zone_mapping",
            format!("{}:{}", self.carrier_code, destination),
        ))
    }

    /// Returns all explicit mappings.
    pub fn mappings(&self) -> impl Iterator<Item = (CountryCode, Zone)> + '_ {
        self.mappings.iter().map(|(c, z)| (*c, *z))
    }

    /// Number of explicit mappings.
    pub fn len(&self) -> usize {
        self.mappings.len()
    }

    /// Whether no explicit mappings exist.
    pub fn is_empty(&self) -> bool {
        self.mappings.is_empty()
    }
}

/// A convenience builder for common European zone layouts.
pub fn western_europe_table(carrier_code: impl Into<String>, origin: CountryCode) -> DomainResult<ZoneTable> {
    let mut table = ZoneTable::new(carrier_code, origin)?;
    for country in CountryCode::all() {
        let zone = if *country == origin {
            Zone::Domestic
        } else if is_central_europe(*country) && is_central_europe(origin) {
            Zone::Regional
        } else {
            Zone::International(1)
        };
        table.insert(*country, zone);
    }
    Ok(table)
}

fn is_central_europe(country: CountryCode) -> bool {
    matches!(country, CountryCode::DE | CountryCode::AT | CountryCode::CH | CountryCode::FR | CountryCode::NL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_table_resolves_domestic_and_mapped() {
        let mut table = ZoneTable::new("DHL", CountryCode::DE).unwrap();
        table.insert(CountryCode::DE, Zone::Domestic);
        table.insert(CountryCode::AT, Zone::Regional);
        assert_eq!(table.zone_for(CountryCode::DE).unwrap(), Zone::Domestic);
        assert_eq!(table.zone_for(CountryCode::AT).unwrap(), Zone::Regional);
    }

    #[test]
    fn zone_table_uses_default() {
        let table = ZoneTable::new("UPS", CountryCode::DE)
            .unwrap()
            .with_default_zone(Zone::International(2));
        assert_eq!(table.zone_for(CountryCode::US).unwrap(), Zone::International(2));
    }

    #[test]
    fn western_europe_table_has_all_supported_countries() {
        let table = western_europe_table("DHL", CountryCode::DE).unwrap();
        assert_eq!(table.len(), CountryCode::all().len());
        assert_eq!(table.zone_for(CountryCode::DE).unwrap(), Zone::Domestic);
        assert_eq!(table.zone_for(CountryCode::AT).unwrap(), Zone::Regional);
    }
}
