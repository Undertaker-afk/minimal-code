//! Order domain events emitted on state transitions and other lifecycle changes.
//!
//! Events are plain data structs. The crate emits/returns them; callers decide
//! how to persist or publish. No external event bus dependency is introduced.

use std::collections::BTreeMap;
use std::fmt;

use depot_core::{Money, Timestamp};

use crate::model::Order;
use crate::state::{OrderState, OrderTransition};

/// Kind of order event.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OrderEventKind {
    /// Order created in Draft state.
    Created,
    /// State transition occurred.
    Transition { from: OrderState, to: OrderState },
    /// Line added to an order.
    LineAdded { line_id: String },
    /// Line removed from an order.
    LineRemoved { line_id: String },
    /// Line quantity updated.
    LineQuantityUpdated {
        line_id: String,
        old_qty: i64,
        new_qty: i64,
    },
    /// Order-level discount changed.
    OrderDiscountChanged { old_bps: i64, new_bps: i64 },
    /// Note updated.
    NoteUpdated,
    /// Metadata entry set.
    MetadataSet { key: String },
}

impl OrderEventKind {
    pub fn code(&self) -> &'static str {
        match self {
            OrderEventKind::Created => "order.created",
            OrderEventKind::Transition { .. } => "order.transition",
            OrderEventKind::LineAdded { .. } => "order.line_added",
            OrderEventKind::LineRemoved { .. } => "order.line_removed",
            OrderEventKind::LineQuantityUpdated { .. } => "order.line_quantity_updated",
            OrderEventKind::OrderDiscountChanged { .. } => "order.discount_changed",
            OrderEventKind::NoteUpdated => "order.note_updated",
            OrderEventKind::MetadataSet { .. } => "order.metadata_set",
        }
    }
}

impl fmt::Display for OrderEventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderEventKind::Transition { from, to } => {
                write!(f, "order.transition({}->{})", from.code(), to.code())
            }
            OrderEventKind::LineAdded { line_id } => write!(f, "order.line_added({line_id})"),
            OrderEventKind::LineRemoved { line_id } => write!(f, "order.line_removed({line_id})"),
            OrderEventKind::LineQuantityUpdated {
                line_id,
                old_qty,
                new_qty,
            } => write!(f, "order.line_quantity_updated({line_id}:{old_qty}->{new_qty})"),
            OrderEventKind::OrderDiscountChanged { old_bps, new_bps } => {
                write!(f, "order.discount_changed({old_bps}->{new_bps})")
            }
            OrderEventKind::MetadataSet { key } => write!(f, "order.metadata_set({key})"),
            other => f.write_str(other.code()),
        }
    }
}

/// A domain event emitted during the order lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderEvent {
    pub kind: OrderEventKind,
    pub order_id: String,
    pub customer_id: String,
    pub at: Timestamp,
    /// Optional human-readable reason.
    pub reason: Option<String>,
    /// Optional monetary amount relevant to the event (e.g. refund amount).
    pub amount: Option<Money>,
    /// Extensible metadata.
    pub metadata: BTreeMap<String, String>,
}

impl OrderEvent {
    fn base(kind: OrderEventKind, order: &Order, at: Timestamp) -> Self {
        Self {
            kind,
            order_id: order.id.to_string(),
            customer_id: order.customer_id.to_string(),
            at,
            reason: None,
            amount: None,
            metadata: BTreeMap::new(),
        }
    }

    pub fn created(order: &Order) -> Self {
        Self::base(OrderEventKind::Created, order, order.created_at)
    }

    pub fn from_transition(order: &Order, tr: &OrderTransition) -> Self {
        let mut ev = Self::base(
            OrderEventKind::Transition {
                from: tr.from,
                to: tr.to,
            },
            order,
            tr.at,
        );
        ev.reason = Some(tr.reason.clone());
        ev
    }

    pub fn line_added(order: &Order, line_id: impl Into<String>, at: Timestamp) -> Self {
        Self::base(
            OrderEventKind::LineAdded {
                line_id: line_id.into(),
            },
            order,
            at,
        )
    }

    pub fn line_removed(order: &Order, line_id: impl Into<String>, at: Timestamp) -> Self {
        Self::base(
            OrderEventKind::LineRemoved {
                line_id: line_id.into(),
            },
            order,
            at,
        )
    }

    pub fn line_quantity_updated(
        order: &Order,
        line_id: impl Into<String>,
        old_qty: i64,
        new_qty: i64,
        at: Timestamp,
    ) -> Self {
        Self::base(
            OrderEventKind::LineQuantityUpdated {
                line_id: line_id.into(),
                old_qty,
                new_qty,
            },
            order,
            at,
        )
    }

    pub fn order_discount_changed(
        order: &Order,
        old_bps: i64,
        new_bps: i64,
        at: Timestamp,
    ) -> Self {
        Self::base(
            OrderEventKind::OrderDiscountChanged { old_bps, new_bps },
            order,
            at,
        )
    }

    pub fn note_updated(order: &Order, at: Timestamp) -> Self {
        Self::base(OrderEventKind::NoteUpdated, order, at)
    }

    pub fn metadata_set(order: &Order, key: impl Into<String>, at: Timestamp) -> Self {
        Self::base(
            OrderEventKind::MetadataSet { key: key.into() },
            order,
            at,
        )
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        let r = reason.into();
        self.reason = if r.trim().is_empty() { None } else { Some(r) };
        self
    }

    pub fn with_amount(mut self, amount: Money) -> Self {
        self.amount = Some(amount);
        self
    }

    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }
}

impl fmt::Display for OrderEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] order={} customer={} at={}",
            self.kind.code(),
            self.order_id,
            self.customer_id,
            self.at
        )?;
        if let Some(reason) = &self.reason {
            write!(f, " reason={reason:?}")?;
        }
        Ok(())
    }
}

/// Collect transition events from an order's history.
pub fn events_from_history(order: &Order) -> Vec<OrderEvent> {
    let mut out = Vec::with_capacity(order.history.len() + 1);
    out.push(OrderEvent::created(order));
    for tr in &order.history {
        out.push(OrderEvent::from_transition(order, tr));
    }
    out
}

/// Build a transition event for a specific target state if present in history.
pub fn find_transition_event(events: &[OrderEvent], to: OrderState) -> Option<&OrderEvent> {
    events
        .iter()
        .find(|e| matches!(e.kind, OrderEventKind::Transition { to: t, .. } if t == to))
}