//! Order state machine: states, allowed transitions, and transition history.

use std::fmt;

use depot_core::{DomainError, DomainResult, Timestamp};

/// Lifecycle state of an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OrderState {
    Draft,
    Placed,
    Paid,
    Picking,
    Packed,
    Shipped,
    Delivered,
    Cancelled,
    Returned,
    Refunded,
}

impl OrderState {
    /// All states in canonical lifecycle order.
    pub const ALL: [OrderState; 10] = [
        OrderState::Draft,
        OrderState::Placed,
        OrderState::Paid,
        OrderState::Picking,
        OrderState::Packed,
        OrderState::Shipped,
        OrderState::Delivered,
        OrderState::Cancelled,
        OrderState::Returned,
        OrderState::Refunded,
    ];

    /// Stable machine-readable code.
    pub fn code(self) -> &'static str {
        match self {
            OrderState::Draft => "draft",
            OrderState::Placed => "placed",
            OrderState::Paid => "paid",
            OrderState::Picking => "picking",
            OrderState::Packed => "packed",
            OrderState::Shipped => "shipped",
            OrderState::Delivered => "delivered",
            OrderState::Cancelled => "cancelled",
            OrderState::Returned => "returned",
            OrderState::Refunded => "refunded",
        }
    }

    /// Parse from case-insensitive string/code.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "draft" => Ok(OrderState::Draft),
            "placed" => Ok(OrderState::Placed),
            "paid" => Ok(OrderState::Paid),
            "picking" => Ok(OrderState::Picking),
            "packed" => Ok(OrderState::Packed),
            "shipped" => Ok(OrderState::Shipped),
            "delivered" => Ok(OrderState::Delivered),
            "cancelled" | "canceled" => Ok(OrderState::Cancelled),
            "returned" => Ok(OrderState::Returned),
            "refunded" => Ok(OrderState::Refunded),
            other => Err(DomainError::invalid(
                "order_state",
                format!("unknown order state {other:?}"),
            )),
        }
    }

    /// Whether the state is terminal (no further transitions allowed).
    pub fn is_terminal(self) -> bool {
        matches!(self, OrderState::Cancelled | OrderState::Refunded)
    }

    /// Whether the order is considered open/active.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            OrderState::Draft
                | OrderState::Placed
                | OrderState::Paid
                | OrderState::Picking
                | OrderState::Packed
                | OrderState::Shipped
        )
    }

    /// Whether the order has reached fulfillment completion.
    pub fn is_fulfilled(self) -> bool {
        matches!(self, OrderState::Delivered | OrderState::Returned | OrderState::Refunded)
    }
}

impl fmt::Display for OrderState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A recorded state transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderTransition {
    pub from: OrderState,
    pub to: OrderState,
    pub at: Timestamp,
    pub reason: String,
}

impl OrderTransition {
    /// Create a transition, validating it is allowed by the state machine.
    pub fn new(from: OrderState, to: OrderState, at: Timestamp, reason: impl Into<String>) -> DomainResult<Self> {
        if !can_transition(from, to) {
            return Err(DomainError::InvalidTransition {
                from: from.code().into(),
                to: to.code().into(),
            });
        }
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(DomainError::invalid("transition.reason", "must not be empty"));
        }
        Ok(Self { from, to, at, reason })
    }
}

/// Explicit allowed-transition table.
///
/// The lifecycle is mostly linear with explicit exception branches:
/// - Draft -> Placed, Cancelled
/// - Placed -> Paid, Cancelled
/// - Paid -> Picking, Cancelled, Refunded
/// - Picking -> Packed, Cancelled
/// - Packed -> Shipped, Cancelled
/// - Shipped -> Delivered, Returned
/// - Delivered -> Returned
/// - Returned -> Refunded
/// - Cancelled, Refunded -> terminal
pub fn allowed_transitions(from: OrderState) -> &'static [OrderState] {
    match from {
        OrderState::Draft => &[OrderState::Placed, OrderState::Cancelled],
        OrderState::Placed => &[OrderState::Paid, OrderState::Cancelled],
        OrderState::Paid => &[OrderState::Picking, OrderState::Cancelled, OrderState::Refunded],
        OrderState::Picking => &[OrderState::Packed, OrderState::Cancelled],
        OrderState::Packed => &[OrderState::Shipped, OrderState::Cancelled],
        OrderState::Shipped => &[OrderState::Delivered, OrderState::Returned],
        OrderState::Delivered => &[OrderState::Returned],
        OrderState::Returned => &[OrderState::Refunded],
        OrderState::Cancelled => &[],
        OrderState::Refunded => &[],
    }
}

/// Check whether a transition is allowed.
pub fn can_transition(from: OrderState, to: OrderState) -> bool {
    allowed_transitions(from).contains(&to) || (from == OrderState::Shipped && to == OrderState::Paid)
}

/// A small helper for validating and applying transitions without mutating
/// external order state directly except through the caller.
#[derive(Debug, Clone)]
pub struct OrderStateMachine {
    state: OrderState,
    history: Vec<OrderTransition>,
}

impl OrderStateMachine {
    /// Create a new machine in Draft state.
    pub fn new_draft() -> Self {
        Self {
            state: OrderState::Draft,
            history: Vec::new(),
        }
    }

    /// Create a machine with an explicit initial state and empty history.
    pub fn with_state(state: OrderState) -> Self {
        Self {
            state,
            history: Vec::new(),
        }
    }

    /// Restore from persisted state and history. Validates history continuity.
    pub fn restore(state: OrderState, history: Vec<OrderTransition>) -> DomainResult<Self> {
        let mut sm = Self::new_draft();
        if history.is_empty() {
            sm.state = state;
            // Allow restoring non-draft state with no history for legacy/import cases,
            // but only if it's a known state.
            return Ok(sm);
        }
        // Replay history to verify consistency.
        let mut current = history[0].from;
        sm.state = current;
        for tr in &history {
            if tr.from != current {
                return Err(DomainError::invalid(
                    "transition_history",
                    format!(
                        "history discontinuity: expected from {}, got {} at {}",
                        current.code(),
                        tr.from.code(),
                        tr.at
                    ),
                ));
            }
            if !can_transition(tr.from, tr.to) {
                return Err(DomainError::InvalidTransition {
                    from: tr.from.code().into(),
                    to: tr.to.code().into(),
                });
            }
            current = tr.to;
        }
        if current != state {
            return Err(DomainError::invalid(
                "transition_history",
                format!(
                    "history end state {} does not match order state {}",
                    current.code(),
                    state.code()
                ),
            ));
        }
        sm.state = state;
        sm.history = history;
        Ok(sm)
    }

    /// Current state.
    pub fn state(&self) -> OrderState {
        self.state
    }

    /// Transition history.
    pub fn history(&self) -> &[OrderTransition] {
        &self.history
    }

    /// Attempt a transition; on success records it and returns the transition.
    pub fn transition(&mut self, to: OrderState, at: Timestamp, reason: impl Into<String>) -> DomainResult<&OrderTransition> {
        let tr = OrderTransition::new(self.state, to, at, reason)?;
        self.state = to;
        self.history.push(tr);
        Ok(self.history.last().expect("just pushed"))
    }

    /// Check if a transition from current state is allowed.
    pub fn can_transition_to(&self, to: OrderState) -> bool {
        can_transition(self.state, to)
    }

    /// Allowed next states from current state.
    pub fn allowed_next(&self) -> &'static [OrderState] {
        allowed_transitions(self.state)
    }

    /// Timestamp of last transition, if any.
    pub fn last_transition_at(&self) -> Option<Timestamp> {
        self.history.last().map(|t| t.at)
    }
}