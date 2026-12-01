//! Tracking events, status derivation, and shipment timelines.
//!
//! Tracking is modeled as an append-only event log. Status is derived from the
//! latest meaningful event, with validation for invalid transitions.

use depot_core::{DomainError, DomainResult, ShipmentId, Timestamp};
use std::fmt;

/// High-level tracking status derived from events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TrackingStatus {
    /// Label created, not yet handed to carrier.
    LabelCreated,
    /// Carrier accepted parcel.
    PickedUp,
    /// Moving through carrier network.
    InTransit,
    /// Arrived at a hub/facility.
    AtFacility,
    /// Out for final delivery.
    OutForDelivery,
    /// Delivered successfully.
    Delivered,
    /// Delivery attempt failed.
    DeliveryAttemptFailed,
    /// Held for pickup, customs, or exception handling.
    ExceptionHeld,
    /// Returned to sender.
    Returned,
    /// Cancelled before pickup.
    Cancelled,
}

impl TrackingStatus {
    /// Stable machine-readable code.
    pub fn code(self) -> &'static str {
        match self {
            TrackingStatus::LabelCreated => "label_created",
            TrackingStatus::PickedUp => "picked_up",
            TrackingStatus::InTransit => "in_transit",
            TrackingStatus::AtFacility => "at_facility",
            TrackingStatus::OutForDelivery => "out_for_delivery",
            TrackingStatus::Delivered => "delivered",
            TrackingStatus::DeliveryAttemptFailed => "delivery_attempt_failed",
            TrackingStatus::ExceptionHeld => "exception_held",
            TrackingStatus::Returned => "returned",
            TrackingStatus::Cancelled => "cancelled",
        }
    }

    /// Whether this status is terminal.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TrackingStatus::Delivered | TrackingStatus::Returned | TrackingStatus::Cancelled
        )
    }

    /// Whether transition from `self` to `next` is allowed.
    pub fn can_transition_to(self, next: TrackingStatus) -> bool {
        if self == next {
            return true;
        }
        if self.is_terminal() {
            return false;
        }
        match self {
            TrackingStatus::LabelCreated => matches!(
                next,
                TrackingStatus::PickedUp | TrackingStatus::Cancelled | TrackingStatus::ExceptionHeld
            ),
            TrackingStatus::PickedUp => matches!(
                next,
                TrackingStatus::InTransit
                    | TrackingStatus::AtFacility
                    | TrackingStatus::ExceptionHeld
                    | TrackingStatus::Returned
            ),
            TrackingStatus::InTransit => matches!(
                next,
                TrackingStatus::AtFacility
                    | TrackingStatus::OutForDelivery
                    | TrackingStatus::Delivered
                    | TrackingStatus::DeliveryAttemptFailed
                    | TrackingStatus::ExceptionHeld
                    | TrackingStatus::Returned
            ),
            TrackingStatus::AtFacility => matches!(
                next,
                TrackingStatus::InTransit
                    | TrackingStatus::OutForDelivery
                    | TrackingStatus::ExceptionHeld
                    | TrackingStatus::Returned
            ),
            TrackingStatus::OutForDelivery => matches!(
                next,
                TrackingStatus::Delivered
                    | TrackingStatus::DeliveryAttemptFailed
                    | TrackingStatus::AtFacility
                    | TrackingStatus::ExceptionHeld
                    | TrackingStatus::Returned
            ),
            TrackingStatus::DeliveryAttemptFailed => matches!(
                next,
                TrackingStatus::AtFacility
                    | TrackingStatus::InTransit
                    | TrackingStatus::OutForDelivery
                    | TrackingStatus::ExceptionHeld
                    | TrackingStatus::Returned
            ),
            TrackingStatus::ExceptionHeld => matches!(
                next,
                TrackingStatus::InTransit
                    | TrackingStatus::AtFacility
                    | TrackingStatus::OutForDelivery
                    | TrackingStatus::Returned
                    | TrackingStatus::Delivered
            ),
            TrackingStatus::Delivered | TrackingStatus::Returned | TrackingStatus::Cancelled => false,
        }
    }
}

impl fmt::Display for TrackingStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A single tracking event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackingEvent {
    /// Event timestamp.
    pub occurred_at: Timestamp,
    /// Status after this event.
    pub status: TrackingStatus,
    /// Location, e.g. "Berlin DE HUB".
    pub location: Option<String>,
    /// Human-readable description.
    pub description: String,
    /// Optional carrier event code.
    pub carrier_code: Option<String>,
}

impl TrackingEvent {
    /// Creates and validates an event.
    pub fn new(
        occurred_at: Timestamp,
        status: TrackingStatus,
        description: impl Into<String>,
    ) -> DomainResult<Self> {
        let ev = Self {
            occurred_at,
            status,
            location: None,
            description: description.into(),
            carrier_code: None,
        };
        ev.validate()?;
        Ok(ev)
    }

    /// Sets location.
    pub fn with_location(mut self, location: impl Into<String>) -> Self {
        let loc = location.into();
        self.location = if loc.trim().is_empty() { None } else { Some(loc) };
        self
    }

    /// Sets carrier event code.
    pub fn with_carrier_code(mut self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.carrier_code = if code.trim().is_empty() { None } else { Some(code) };
        self
    }

    /// Validates the event.
    pub fn validate(&self) -> DomainResult<()> {
        if self.description.trim().is_empty() {
            return Err(DomainError::invalid("description", "must not be empty"));
        }
        if self.description.chars().count() > 240 {
            return Err(DomainError::invalid("description", "must be <= 240 chars"));
        }
        if let Some(loc) = &self.location {
            if loc.chars().count() > 120 {
                return Err(DomainError::invalid("location", "must be <= 120 chars"));
            }
        }
        Ok(())
    }
}

/// Append-only tracking timeline for a shipment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackingTimeline {
    shipment_id: ShipmentId,
    tracking_number: String,
    events: Vec<TrackingEvent>,
}

impl TrackingTimeline {
    /// Creates an empty timeline.
    pub fn new(shipment_id: ShipmentId, tracking_number: impl Into<String>) -> DomainResult<Self> {
        let tracking_number = tracking_number.into();
        if tracking_number.trim().is_empty() {
            return Err(DomainError::invalid("tracking_number", "must not be empty"));
        }
        Ok(Self {
            shipment_id,
            tracking_number,
            events: Vec::new(),
        })
    }

    /// Shipment identifier.
    pub fn shipment_id(&self) -> &ShipmentId {
        &self.shipment_id
    }

    /// Tracking number.
    pub fn tracking_number(&self) -> &str {
        &self.tracking_number
    }

    /// All events in append order.
    pub fn events(&self) -> &[TrackingEvent] {
        &self.events
    }

    /// Current status, if any event exists.
    pub fn current_status(&self) -> Option<TrackingStatus> {
        self.events.last().map(|e| e.status)
    }

    /// Last event timestamp.
    pub fn last_updated_at(&self) -> Option<Timestamp> {
        self.events.last().map(|e| e.occurred_at)
    }

    /// Whether timeline has reached a terminal status.
    pub fn is_terminal(&self) -> bool {
        self.current_status().is_some_and(|s| s.is_terminal())
    }

    /// Appends an event after validating transition and timestamp monotonicity.
    pub fn push(&mut self, event: TrackingEvent) -> DomainResult<()> {
        event.validate()?;
        if let Some(last) = self.events.last() {
            if event.occurred_at < last.occurred_at {
                return Err(DomainError::invalid(
                    "occurred_at",
                    format!(
                        "event timestamp {} is before last event {}",
                        event.occurred_at, last.occurred_at
                    ),
                ));
            }
            if !last.status.can_transition_to(event.status) {
                return Err(DomainError::InvalidTransition {
                    from: last.status.code().to_string(),
                    to: event.status.code().to_string(),
                });
            }
        }
        self.events.push(event);
        Ok(())
    }

    /// Returns events matching a status.
    pub fn events_with_status(&self, status: TrackingStatus) -> Vec<&TrackingEvent> {
        self.events.iter().filter(|e| e.status == status).collect()
    }

    /// Derives status from the latest event, defaulting to LabelCreated only when
    /// timeline has no events and caller explicitly wants a default; otherwise None.
    pub fn derived_status(&self) -> Option<TrackingStatus> {
        self.current_status()
    }
}

/// Derives status from an event slice without mutating timeline state.
pub fn derive_status(events: &[TrackingEvent]) -> DomainResult<Option<TrackingStatus>> {
    let mut current: Option<TrackingStatus> = None;
    let mut last_ts: Option<Timestamp> = None;
    for event in events {
        event.validate()?;
        if let Some(ts) = last_ts {
            if event.occurred_at < ts {
                return Err(DomainError::invalid("occurred_at", "events not monotonic"));
            }
        }
        if let Some(cur) = current {
            if !cur.can_transition_to(event.status) {
                return Err(DomainError::InvalidTransition {
                    from: cur.code().to_string(),
                    to: event.status.code().to_string(),
                });
            }
        }
        last_ts = Some(event.occurred_at);
        current = Some(event.status);
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::ShipmentId;

    #[test]
    fn status_transition_rules() {
        assert!(TrackingStatus::LabelCreated.can_transition_to(TrackingStatus::PickedUp));
        assert!(TrackingStatus::InTransit.can_transition_to(TrackingStatus::Delivered));
        assert!(!TrackingStatus::Delivered.can_transition_to(TrackingStatus::InTransit));
        assert!(!TrackingStatus::LabelCreated.can_transition_to(TrackingStatus::Delivered));
    }

    #[test]
    fn timeline_append_validates_transition_and_time() {
        let mut tl = TrackingTimeline::new(ShipmentId::new("SHP-1"), "TRK123").unwrap();
        tl.push(TrackingEvent::new(Timestamp::from_millis(100), TrackingStatus::LabelCreated, "created").unwrap()).unwrap();
        tl.push(TrackingEvent::new(Timestamp::from_millis(200), TrackingStatus::PickedUp, "picked up").unwrap()).unwrap();
        let err = tl.push(TrackingEvent::new(Timestamp::from_millis(150), TrackingStatus::InTransit, "late").unwrap()).unwrap_err();
        assert_eq!(err.code(), "invalid");
        let err = tl.push(TrackingEvent::new(Timestamp::from_millis(300), TrackingStatus::Delivered, "bad").unwrap()).unwrap_err();
        assert!(matches!(err, DomainError::InvalidTransition { .. }));
    }

    #[test]
    fn derive_status_from_events() {
        let events = vec![
            TrackingEvent::new(Timestamp::from_millis(1), TrackingStatus::LabelCreated, "c").unwrap(),
            TrackingEvent::new(Timestamp::from_millis(2), TrackingStatus::PickedUp, "p").unwrap(),
            TrackingEvent::new(Timestamp::from_millis(3), TrackingStatus::InTransit, "t").unwrap(),
        ];
        assert_eq!(derive_status(&events).unwrap(), Some(TrackingStatus::InTransit));
    }
}
