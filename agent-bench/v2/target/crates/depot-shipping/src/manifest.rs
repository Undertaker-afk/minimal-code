//! Shipment manifest and end-of-day close.
//!
//! A manifest groups shipments handed to a carrier for a given day. Closing a
//! manifest is an explicit end-of-day operation that freezes its contents and
//! records a close timestamp.

use depot_core::{DomainError, DomainResult, Money, ShipmentId, Timestamp};
use std::collections::BTreeSet;

/// Status of a manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestStatus {
    /// Manifest accepts shipments.
    Open,
    /// Manifest has been closed; no further shipments can be added.
    Closed,
}

impl ManifestStatus {
    /// Stable code.
    pub fn code(self) -> &'static str {
        match self {
            ManifestStatus::Open => "open",
            ManifestStatus::Closed => "closed",
        }
    }

    /// Whether the manifest is closed.
    pub fn is_closed(self) -> bool {
        matches!(self, ManifestStatus::Closed)
    }
}

/// A single shipment entry in a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    /// Shipment identifier.
    pub shipment_id: ShipmentId,
    /// Tracking number.
    pub tracking_number: String,
    /// Carrier code.
    pub carrier_code: String,
    /// Service code.
    pub service_code: String,
    /// Destination country code.
    pub destination_country: String,
    /// Total charge for the shipment.
    pub total_charge: Money,
    /// Gross weight in grams.
    pub weight_grams: u32,
    /// Package count.
    pub package_count: u32,
    /// Time added to manifest.
    pub added_at: Timestamp,
}

impl ManifestEntry {
    /// Validates the entry.
    pub fn validate(&self) -> DomainResult<()> {
        if self.tracking_number.trim().is_empty() {
            return Err(DomainError::invalid("tracking_number", "must not be empty"));
        }
        if self.carrier_code.trim().is_empty() {
            return Err(DomainError::invalid("carrier_code", "must not be empty"));
        }
        if self.service_code.trim().is_empty() {
            return Err(DomainError::invalid("service_code", "must not be empty"));
        }
        if self.destination_country.trim().is_empty() {
            return Err(DomainError::invalid("destination_country", "must not be empty"));
        }
        if self.weight_grams == 0 {
            return Err(DomainError::invalid("weight_grams", "must be > 0"));
        }
        if self.package_count == 0 {
            return Err(DomainError::invalid("package_count", "must be > 0"));
        }
        Ok(())
    }
}

/// A carrier manifest for end-of-day handoff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// Manifest identifier.
    pub id: String,
    /// Carrier code.
    pub carrier_code: String,
    /// Manifest status.
    pub status: ManifestStatus,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Close timestamp, set at end-of-day close.
    pub closed_at: Option<Timestamp>,
    /// Entries in insertion order.
    entries: Vec<ManifestEntry>,
    /// Shipment IDs for duplicate detection.
    shipment_ids: BTreeSet<String>,
}

impl Manifest {
    /// Creates a new open manifest.
    pub fn new(id: impl Into<String>, carrier_code: impl Into<String>, created_at: Timestamp) -> DomainResult<Self> {
        let id = id.into();
        let carrier_code = carrier_code.into();
        if id.trim().is_empty() {
            return Err(DomainError::invalid("manifest_id", "must not be empty"));
        }
        if carrier_code.trim().is_empty() {
            return Err(DomainError::invalid("carrier_code", "must not be empty"));
        }
        Ok(Self {
            id,
            carrier_code,
            status: ManifestStatus::Open,
            created_at,
            closed_at: None,
            entries: Vec::new(),
            shipment_ids: BTreeSet::new(),
        })
    }

    /// Returns entries.
    pub fn entries(&self) -> &[ManifestEntry] {
        &self.entries
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether manifest has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds a shipment entry. Fails if closed or duplicate shipment.
    pub fn add_entry(&mut self, entry: ManifestEntry) -> DomainResult<()> {
        if self.status.is_closed() {
            return Err(DomainError::Conflict(format!(
                "manifest {} is closed",
                self.id
            )));
        }
        entry.validate()?;
        if entry.carrier_code != self.carrier_code {
            return Err(DomainError::invalid(
                "carrier_code",
                format!(
                    "entry carrier {} does not match manifest carrier {}",
                    entry.carrier_code, self.carrier_code
                ),
            ));
        }
        let sid = entry.shipment_id.as_str().to_string();
        if !self.shipment_ids.insert(sid.clone()) {
            return Err(DomainError::Conflict(format!(
                "shipment {sid} already present in manifest {}",
                self.id
            )));
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Closes the manifest as an end-of-day operation.
    ///
    /// Closed manifests cannot accept new entries. Closing an already-closed
    /// manifest is an error to make the operation explicit.
    pub fn close(&mut self, closed_at: Timestamp) -> DomainResult<ManifestCloseReport> {
        if self.status.is_closed() {
            return Err(DomainError::Conflict(format!(
                "manifest {} already closed",
                self.id
            )));
        }
        if closed_at < self.created_at {
            return Err(DomainError::invalid(
                "closed_at",
                "close timestamp must be >= created_at",
            ));
        }
        self.status = ManifestStatus::Closed;
        self.closed_at = Some(closed_at);
        Ok(self.close_report())
    }

    /// Builds a close/report summary for the manifest's current state.
    pub fn close_report(&self) -> ManifestCloseReport {
        let mut total_weight_grams = 0u32;
        let mut total_packages = 0u32;
        let mut currency = None;
        let mut totals_by_currency: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
        for e in &self.entries {
            total_weight_grams = total_weight_grams.saturating_add(e.weight_grams);
            total_packages = total_packages.saturating_add(e.package_count);
            *totals_by_currency.entry(e.total_charge.currency.code().to_string()).or_insert(0) += e.total_charge.minor;
            currency = Some(e.total_charge.currency);
        }
        let total_charge = currency.map(|c| {
            let minor = totals_by_currency.get(c.code()).copied().unwrap_or(0);
            Money::new(minor, c)
        });
        ManifestCloseReport {
            manifest_id: self.id.clone(),
            carrier_code: self.carrier_code.clone(),
            status: self.status,
            shipment_count: self.entries.len(),
            package_count: total_packages,
            total_weight_grams,
            total_charge,
            closed_at: self.closed_at,
        }
    }

    /// Finds an entry by shipment ID.
    pub fn find_entry(&self, shipment_id: &ShipmentId) -> Option<&ManifestEntry> {
        self.entries.iter().find(|e| &e.shipment_id == shipment_id)
    }
}

/// Summary produced when a manifest is closed or queried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestCloseReport {
    /// Manifest identifier.
    pub manifest_id: String,
    /// Carrier code.
    pub carrier_code: String,
    /// Status at report time.
    pub status: ManifestStatus,
    /// Number of shipments.
    pub shipment_count: usize,
    /// Total package count.
    pub package_count: u32,
    /// Total weight in grams.
    pub total_weight_grams: u32,
    /// Total charge when all entries share a currency.
    pub total_charge: Option<Money>,
    /// Close timestamp.
    pub closed_at: Option<Timestamp>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Currency;

    fn entry(id: &str, tracking: &str) -> ManifestEntry {
        ManifestEntry {
            shipment_id: ShipmentId::new(id),
            tracking_number: tracking.to_string(),
            carrier_code: "DHL".to_string(),
            service_code: "STANDARD".to_string(),
            destination_country: "DE".to_string(),
            total_charge: Money::new(10_00, Currency::Eur),
            weight_grams: 1000,
            package_count: 1,
            added_at: Timestamp::from_millis(10),
        }
    }

    #[test]
    fn manifest_add_and_close() {
        let mut m = Manifest::new("M1", "DHL", Timestamp::from_millis(1)).unwrap();
        m.add_entry(entry("S1", "T1")).unwrap();
        m.add_entry(entry("S2", "T2")).unwrap();
        let report = m.close(Timestamp::from_millis(2)).unwrap();
        assert_eq!(report.shipment_count, 2);
        assert_eq!(report.package_count, 2);
        assert_eq!(report.total_charge.unwrap(), Money::new(20_00, Currency::Eur));
        assert!(m.status.is_closed());
        assert!(m.add_entry(entry("S3", "T3")).is_err());
    }

    #[test]
    fn manifest_rejects_duplicate_or_wrong_carrier() {
        let mut m = Manifest::new("M1", "DHL", Timestamp::from_millis(1)).unwrap();
        m.add_entry(entry("S1", "T1")).unwrap();
        let err = m.add_entry(entry("S1", "T2")).unwrap_err();
        assert_eq!(err.code(), "conflict");
        let mut wrong = entry("S2", "T2");
        wrong.carrier_code = "UPS".to_string();
        let err = m.add_entry(wrong).unwrap_err();
        assert_eq!(err.code(), "invalid");
    }
}
