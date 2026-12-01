//! Shipping and logistics domain for the depot workspace.
//!
//! This crate models the outbound shipping side of fulfillment: address
//! normalization, parcel sizing, box packing, carrier rating, zone mapping,
//! transit estimation, tracking, labels, and end-of-day manifest close.
//! A [`ShippingService`](service::ShippingService) facade wires it all together.
//!
//! All monetary amounts use [`depot_core::Money`] and all fallible operations
//! return [`depot_core::DomainResult`] / [`depot_core::DomainError`].
//!
//! # Module layout
//!
//! - [`address`] — postal address model, country codes, normalization, and
//!   country-specific postal-code validation (DE/AT/CH/FR/NL/US/GB).
//! - [`parcel`] — parcel dimensions, actual/volumetric weight, and parcel
//!   validation.
//! - [`packing`] — box catalog, order items, and first-fit-decreasing packing
//!   by volume under weight limits.
//! - [`zone`] — carrier zone definitions and country-to-zone lookup tables.
//! - [`transit`] — business-day calendars, holiday sets, and transit-time
//!   estimation.
//! - [`carrier`] — carrier trait, rate/quote/surcharge model, and shared
//!   rating helpers.
//! - [`carriers`] — concrete carrier implementations with static rate tables.
//! - [`rate`] — rate shopping across carriers (cheapest, fastest, best value).
//! - [`tracking`] — tracking events, status derivation, and shipment timeline.
//! - [`label`] — deterministic tracking-number generation with check digit and
//!   plain-text shipping label rendering.
//! - [`manifest`] — shipment manifest and end-of-day close.
//! - [`service`] — ShippingService facade that wires validation, packing, rating,
//!   label creation, tracking, and manifest management into a single workflow.
//!
//! # Design notes
//!
//! - No randomness and no wall-clock reads in domain logic. Callers pass
//!   timestamps / clocks explicitly.
//! - Carriers are pure data + deterministic computation; rate tables are loaded
//!   from in-memory structs, not files or network.
//! - Packing is deterministic: items are sorted by descending volume, then
//!   descending weight, then SKU for stable tie-breaking.
//! - Manifests are immutable once closed; the end-of-day close operation
//!   produces a final report with total counts, weight, and charges.
//! - All inputs should be normalized through the [`address`] module before
//!   shipping operations are invoked.

pub mod address;
pub mod carrier;
pub mod carriers;
pub mod label;
pub mod manifest;
pub mod packing;
pub mod parcel;
pub mod rate;
pub mod service;
pub mod tracking;
pub mod transit;
pub mod zone;

pub use address::{Address, CountryCode, PostalCodeError};
pub use carrier::{
    Carrier, CarrierQuote, CarrierServiceLevel, QuoteRequest, ShipmentSurcharge, SurchargeKind,
};
pub use label::{Label, LabelFormat, TrackingNumber};
pub use manifest::{Manifest, ManifestCloseReport, ManifestEntry, ManifestStatus};
pub use packing::{BoxSpec, PackedBox, PackedShipment, PackingItem, PackingRequest};
pub use parcel::{DimensionsCm, Parcel, WeightKg};
pub use rate::{RateSelection, RateShopper, ShoppingCriteria};
pub use service::{PrepareShipmentRequest, PreparedShipment, ShippingService};
pub use tracking::{TrackingEvent, TrackingStatus, TrackingTimeline};
pub use transit::{BusinessCalendar, CalendarDate, HolidayCalendar, TransitEstimate};
pub use zone::{Zone, ZoneTable};
