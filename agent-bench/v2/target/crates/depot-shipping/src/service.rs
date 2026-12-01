//! Shipping service facade.
//!
//! [`ShippingService`] wires together address validation, packing, carrier rate
//! shopping, label creation, tracking, and manifest management into a single
//! deterministic workflow.

use crate::address::Address;
use crate::carrier::{Carrier, CarrierQuote, CarrierServiceLevel, QuoteRequest};
use crate::label::{Label, TrackingNumber};
use crate::manifest::{Manifest, ManifestCloseReport, ManifestEntry};
use crate::packing::{pack_first_fit_decreasing, PackedShipment, PackingRequest};
use crate::rate::{RateSelection, RateShopper, ShoppingCriteria};
use crate::tracking::{TrackingEvent, TrackingStatus, TrackingTimeline};
use depot_core::{DomainError, DomainResult, ShipmentId, Timestamp};
use std::collections::BTreeMap;

/// Input for preparing a shipment through the facade.
#[derive(Debug, Clone)]
pub struct PrepareShipmentRequest {
    /// Shipment identifier.
    pub shipment_id: ShipmentId,
    /// Sender address.
    pub sender: Address,
    /// Recipient address.
    pub recipient: Address,
    /// Packing request.
    pub packing: PackingRequest,
    /// Requested service level.
    pub service: CarrierServiceLevel,
    /// Timestamp used for quoting and label creation.
    pub shipped_at: Timestamp,
    /// Optional order/reference number printed on label.
    pub reference: Option<String>,
    /// Remote-area override.
    pub remote_area: bool,
}

/// Prepared shipment output.
#[derive(Debug, Clone)]
pub struct PreparedShipment {
    /// Packed shipment result.
    pub packed: PackedShipment,
    /// Selected quote.
    pub quote: CarrierQuote,
    /// Tracking number.
    pub tracking_number: TrackingNumber,
    /// Text label.
    pub label: Label,
    /// Initial tracking timeline.
    pub tracking: TrackingTimeline,
}

/// End-to-end shipping facade.
#[derive(Debug, Default)]
pub struct ShippingService {
    shopper: RateShopper,
    manifests: BTreeMap<String, Manifest>,
    timelines: BTreeMap<String, TrackingTimeline>,
    next_tracking_seq: u64,
}

impl ShippingService {
    /// Creates an empty service.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a carrier.
    pub fn add_carrier(&mut self, carrier: Box<dyn Carrier>) {
        self.shopper.add_carrier(carrier);
    }

    /// Adds multiple carriers.
    pub fn extend_carriers<I: IntoIterator<Item = Box<dyn Carrier>>>(&mut self, carriers: I) {
        self.shopper.extend(carriers);
    }

    /// Returns number of configured carriers.
    pub fn carrier_count(&self) -> usize {
        self.shopper.carrier_count()
    }

    /// Validates an address.
    pub fn validate_address(&self, address: &Address) -> DomainResult<()> {
        address.validate()
    }

    /// Packs a shipment.
    pub fn pack(&self, request: &PackingRequest) -> DomainResult<PackedShipment> {
        pack_first_fit_decreasing(request)
    }

    /// Shops for a quote.
    pub fn shop_rate(&self, request: &QuoteRequest, criteria: ShoppingCriteria) -> DomainResult<RateSelection> {
        self.shopper.shop(request, criteria)
    }

    /// Creates or replaces an open manifest for a carrier.
    pub fn open_manifest(&mut self, id: impl Into<String>, carrier_code: impl Into<String>, created_at: Timestamp) -> DomainResult<()> {
        let id = id.into();
        let manifest = Manifest::new(id.clone(), carrier_code, created_at)?;
        self.manifests.insert(id, manifest);
        Ok(())
    }

    /// Gets a manifest by ID.
    pub fn manifest(&self, id: &str) -> Option<&Manifest> {
        self.manifests.get(id)
    }

    /// Gets a mutable manifest by ID.
    pub fn manifest_mut(&mut self, id: &str) -> Option<&mut Manifest> {
        self.manifests.get_mut(id)
    }

    /// Gets a tracking timeline by tracking number.
    pub fn tracking(&self, tracking_number: &str) -> Option<&TrackingTimeline> {
        self.timelines.get(tracking_number)
    }

    /// Appends a tracking event to a known timeline.
    pub fn record_tracking_event(&mut self, tracking_number: &str, event: TrackingEvent) -> DomainResult<()> {
        let timeline = self.timelines.get_mut(tracking_number).ok_or_else(|| {
            DomainError::not_found("tracking_timeline", tracking_number.to_string())
        })?;
        timeline.push(event)
    }

    /// Closes a manifest.
    pub fn close_manifest(&mut self, id: &str, closed_at: Timestamp) -> DomainResult<ManifestCloseReport> {
        let manifest = self.manifests.get_mut(id).ok_or_else(|| {
            DomainError::not_found("manifest", id.to_string())
        })?;
        manifest.close(closed_at)
    }

    /// Prepares a shipment: validates, packs, rates, labels, initializes tracking.
    pub fn prepare_shipment(&mut self, request: PrepareShipmentRequest) -> DomainResult<PreparedShipment> {
        request.sender.validate()?;
        request.recipient.validate()?;
        request.packing.validate()?;

        let packed = self.pack(&request.packing)?;
        let first_box = packed.boxes.first().ok_or_else(|| {
            DomainError::invalid("packing", "packing produced no boxes")
        })?;
        let gross = first_box.gross_weight()?;
        let parcel = crate::parcel::Parcel::new(first_box.spec.inner_dimensions, gross)?;

        let quote_request = QuoteRequest::new(
            request.sender.country,
            request.recipient.country,
            parcel,
            request.service,
            request.shipped_at,
            request.recipient.postal_code.clone(),
        )
        .with_remote_area(request.remote_area);
        let selection = self.shop_rate(&quote_request, ShoppingCriteria::Cheapest)?;
        let quote = selection.selected;

        self.next_tracking_seq += 1;
        let tracking_number = TrackingNumber::generate(&quote.carrier_code, &request.shipment_id, self.next_tracking_seq)?;
        let total_weight_grams: u32 = packed
            .boxes
            .iter()
            .map(|b| b.gross_weight().map(|w| w.grams()).unwrap_or(0))
            .fold(0u32, |acc, g| acc.saturating_add(g));

        let label = Label::render_text(
            tracking_number.clone(),
            quote.carrier_code.clone(),
            quote.service,
            request.sender.clone(),
            request.recipient.clone(),
            request.shipped_at,
            total_weight_grams.max(1),
            request.reference.as_deref(),
        )?;

        let mut tracking = TrackingTimeline::new(request.shipment_id.clone(), tracking_number.as_str())?;
        tracking.push(TrackingEvent::new(
            request.shipped_at,
            TrackingStatus::LabelCreated,
            "shipping label created",
        )?)?;
        self.timelines.insert(tracking_number.as_str().to_string(), tracking.clone());

        Ok(PreparedShipment {
            packed,
            quote,
            tracking_number,
            label,
            tracking,
        })
    }

    /// Adds a prepared shipment to a carrier manifest.
    pub fn manifest_prepared(
        &mut self,
        manifest_id: &str,
        shipment_id: ShipmentId,
        prepared: &PreparedShipment,
        added_at: Timestamp,
    ) -> DomainResult<()> {
        let manifest = self.manifests.get_mut(manifest_id).ok_or_else(|| {
            DomainError::not_found("manifest", manifest_id.to_string())
        })?;
        let total_weight_grams: u32 = prepared
            .packed
            .boxes
            .iter()
            .map(|b| b.gross_weight().map(|w| w.grams()).unwrap_or(0))
            .fold(0u32, |acc, g| acc.saturating_add(g));
        let entry = ManifestEntry {
            shipment_id,
            tracking_number: prepared.tracking_number.as_str().to_string(),
            carrier_code: prepared.quote.carrier_code.clone(),
            service_code: prepared.quote.service.code().to_string(),
            destination_country: prepared.label.to.country.as_str().to_string(),
            total_charge: prepared.quote.total_charge,
            weight_grams: total_weight_grams.max(1),
            package_count: prepared.packed.box_count() as u32,
            added_at,
        };
        manifest.add_entry(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::CountryCode;
    use crate::carriers::default_carriers;
    use crate::packing::{default_box_catalog, PackingItem};
    use crate::parcel::{DimensionsCm, WeightKg};
    use depot_core::{Currency, Sku};

    fn addr_de() -> Address {
        Address::new("Sender", "Main 1", None, "Berlin", None, "10115", CountryCode::DE).unwrap()
    }
    fn addr_fr() -> Address {
        Address::new("Rcpt", "Rue 1", None, "Paris", None, "75001", CountryCode::FR).unwrap()
    }

    #[test]
    fn service_prepares_shipment_and_manifest() {
        let mut svc = ShippingService::new();
        svc.extend_carriers(default_carriers().unwrap());
        let packing = PackingRequest::new(
            default_box_catalog().unwrap(),
            vec![PackingItem::new(Sku::new("SKU-1"), DimensionsCm::new(10, 10, 10).unwrap(), WeightKg::from_grams(500).unwrap()).unwrap()],
        )
        .unwrap();
        let prepared = svc
            .prepare_shipment(PrepareShipmentRequest {
                shipment_id: ShipmentId::new("SHP-1"),
                sender: addr_de(),
                recipient: addr_fr(),
                packing,
                service: CarrierServiceLevel::Standard,
                shipped_at: Timestamp::from_millis(100),
                reference: Some("ORD-1".to_string()),
                remote_area: false,
            })
            .unwrap();
        assert_eq!(prepared.tracking.current_status(), Some(TrackingStatus::LabelCreated));
        let carrier_code = prepared.quote.carrier_code.clone();
        svc.open_manifest("M-1", &carrier_code, Timestamp::from_millis(1)).unwrap();
        svc.manifest_prepared("M-1", ShipmentId::new("SHP-1"), &prepared, Timestamp::from_millis(200)).unwrap();
        let report = svc.close_manifest("M-1", Timestamp::from_millis(300)).unwrap();
        assert_eq!(report.shipment_count, 1);
        assert_eq!(report.status.code(), "closed");
        assert!(report.total_charge.unwrap().currency == Currency::Eur);
    }
}
