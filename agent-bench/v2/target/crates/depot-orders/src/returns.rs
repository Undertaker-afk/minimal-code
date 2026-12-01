//! Returns/RMA: return requests, reasons, restocking fees, and refund computation.
//!
//! A `ReturnRequest` captures the customer's intent to return specific order lines.
//! `RefundCalc` computes the refundable amount after restocking fees and
//! optional shipping deductions, respecting the original order's pricing.

use std::fmt;

use depot_core::{Currency, DomainError, DomainResult, Money, OrderId, Timestamp};

use crate::model::{Order, OrderLine};

/// Reason for a return. Affects eligibility and restocking policy in typical flows;
/// policy enforcement is up to the caller, but the reason is captured for audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReturnReason {
    /// Customer changed mind / no longer wanted.
    CustomerRemorse,
    /// Item arrived damaged.
    Damaged,
    /// Wrong item shipped.
    WrongItem,
    /// Item defective / not working.
    Defective,
    /// Item not as described.
    NotAsDescribed,
    /// Delivered too late.
    LateDelivery,
    /// Other reason (see note on request).
    Other,
}

impl ReturnReason {
    /// Parse from case-insensitive string.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "customer_remorse" | "remorse" | "changed_mind" => Ok(ReturnReason::CustomerRemorse),
            "damaged" => Ok(ReturnReason::Damaged),
            "wrong_item" | "wrong" => Ok(ReturnReason::WrongItem),
            "defective" | "faulty" => Ok(ReturnReason::Defective),
            "not_as_described" | "misdescribed" => Ok(ReturnReason::NotAsDescribed),
            "late_delivery" | "late" => Ok(ReturnReason::LateDelivery),
            "other" => Ok(ReturnReason::Other),
            other => Err(DomainError::invalid(
                "return_reason",
                format!("unknown return reason {other:?}"),
            )),
        }
    }

    /// Canonical code.
    pub fn code(self) -> &'static str {
        match self {
            ReturnReason::CustomerRemorse => "customer_remorse",
            ReturnReason::Damaged => "damaged",
            ReturnReason::WrongItem => "wrong_item",
            ReturnReason::Defective => "defective",
            ReturnReason::NotAsDescribed => "not_as_described",
            ReturnReason::LateDelivery => "late_delivery",
            ReturnReason::Other => "other",
        }
    }

    /// Whether the reason is typically seller-fault (affects default restocking policy).
    pub fn is_seller_fault(self) -> bool {
        matches!(
            self,
            ReturnReason::Damaged
                | ReturnReason::WrongItem
                | ReturnReason::Defective
                | ReturnReason::NotAsDescribed
                | ReturnReason::LateDelivery
        )
    }

    /// Default restocking fee bps for this reason when policy uses reason-based defaults.
    /// Seller-fault reasons default to 0; remorse defaults to 1500 (15%).
    pub fn default_restocking_bps(self) -> i64 {
        if self.is_seller_fault() {
            0
        } else {
            match self {
                ReturnReason::CustomerRemorse => 1500,
                ReturnReason::Other => 1000,
                _ => 0,
            }
        }
    }
}

impl fmt::Display for ReturnReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Status of a return request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReturnStatus {
    Requested,
    Approved,
    Rejected,
    InTransit,
    Received,
    Refunded,
    Closed,
}

impl ReturnStatus {
    pub fn code(self) -> &'static str {
        match self {
            ReturnStatus::Requested => "requested",
            ReturnStatus::Approved => "approved",
            ReturnStatus::Rejected => "rejected",
            ReturnStatus::InTransit => "in_transit",
            ReturnStatus::Received => "received",
            ReturnStatus::Refunded => "refunded",
            ReturnStatus::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "requested" => Ok(ReturnStatus::Requested),
            "approved" => Ok(ReturnStatus::Approved),
            "rejected" => Ok(ReturnStatus::Rejected),
            "in_transit" | "intransit" => Ok(ReturnStatus::InTransit),
            "received" => Ok(ReturnStatus::Received),
            "refunded" => Ok(ReturnStatus::Refunded),
            "closed" => Ok(ReturnStatus::Closed),
            other => Err(DomainError::invalid(
                "return_status",
                format!("unknown return status {other:?}"),
            )),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, ReturnStatus::Rejected | ReturnStatus::Closed)
    }
}

impl fmt::Display for ReturnStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A single line being returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnLine {
    /// Order line id being returned.
    pub order_line_id: String,
    /// SKU (denormalized for convenience).
    pub sku: String,
    /// Quantity to return; must be > 0 and <= ordered quantity.
    pub quantity: i64,
    /// Unit price at time of order (captured for refund calc).
    pub unit_price: Money,
    /// Line discount bps from the original order line.
    pub line_discount_bps: i64,
}

impl ReturnLine {
    /// Create and validate a return line.
    pub fn new(
        order_line_id: impl Into<String>,
        sku: impl Into<String>,
        quantity: i64,
        unit_price: Money,
        line_discount_bps: i64,
    ) -> DomainResult<Self> {
        let order_line_id = order_line_id.into();
        let sku = sku.into();
        if order_line_id.trim().is_empty() {
            return Err(DomainError::invalid("return_line.order_line_id", "must not be empty"));
        }
        if sku.trim().is_empty() {
            return Err(DomainError::invalid("return_line.sku", "must not be empty"));
        }
        if quantity <= 0 {
            return Err(DomainError::invalid(
                "return_line.quantity",
                format!("must be > 0, got {quantity}"),
            ));
        }
        if unit_price.minor < 0 {
            return Err(DomainError::invalid("return_line.unit_price", "must not be negative"));
        }
        if !(0..=10_000).contains(&line_discount_bps) {
            return Err(DomainError::invalid(
                "return_line.line_discount_bps",
                "must be 0..=10000",
            ));
        }
        Ok(Self {
            order_line_id,
            sku,
            quantity,
            unit_price,
            line_discount_bps,
        })
    }

    /// Build a return line from an order line and requested quantity.
    pub fn from_order_line(line: &OrderLine, quantity: i64) -> DomainResult<Self> {
        if quantity <= 0 || quantity > line.quantity {
            return Err(DomainError::invalid(
                "return_line.quantity",
                format!(
                    "must be 1..={} for line {}, got {quantity}",
                    line.quantity, line.line_id
                ),
            ));
        }
        Self::new(
            line.line_id.clone(),
            line.sku.to_string(),
            quantity,
            line.unit_price,
            line.line_discount_bps,
        )
    }

    /// Gross refund base for this line: unit_price * quantity.
    pub fn gross(&self) -> Money {
        self.unit_price.times(self.quantity)
    }

    /// Net after original line discount, before restocking fee.
    pub fn net_before_restocking(&self) -> Money {
        let gross = self.gross();
        let disc = gross.apply_bps(self.line_discount_bps);
        gross.checked_sub(disc).unwrap_or(gross)
    }
}

/// A return merchandise authorization request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnRequest {
    /// Unique RMA identifier.
    pub rma_id: String,
    /// Order being returned against.
    pub order_id: OrderId,
    /// Current status.
    pub status: ReturnStatus,
    /// Primary reason.
    pub reason: ReturnReason,
    /// Optional free-text note from customer.
    pub note: Option<String>,
    /// Lines being returned.
    pub lines: Vec<ReturnLine>,
    /// Restocking fee in bps applied to net-before-restocking.
    pub restocking_fee_bps: i64,
    /// Optional flat shipping deduction (e.g. non-refundable original shipping).
    pub shipping_deduction: Money,
    /// When the request was created.
    pub requested_at: Timestamp,
    /// Last status update.
    pub updated_at: Timestamp,
}

impl ReturnRequest {
    /// Create a new return request in `Requested` status.
    pub fn new(
        rma_id: impl Into<String>,
        order_id: OrderId,
        reason: ReturnReason,
        lines: Vec<ReturnLine>,
        requested_at: Timestamp,
        currency: Currency,
    ) -> DomainResult<Self> {
        let rma_id = rma_id.into();
        if rma_id.trim().is_empty() {
            return Err(DomainError::invalid("rma.rma_id", "must not be empty"));
        }
        if lines.is_empty() {
            return Err(DomainError::invalid("rma.lines", "must contain at least one line"));
        }
        // Validate currency consistency across lines and deduction currency.
        for l in &lines {
            if l.unit_price.currency != currency {
                return Err(DomainError::CurrencyMismatch {
                    left: currency.code().into(),
                    right: l.unit_price.currency.code().into(),
                });
            }
        }
        // Check for duplicate line ids.
        let mut seen = std::collections::BTreeSet::new();
        for l in &lines {
            if !seen.insert(l.order_line_id.clone()) {
                return Err(DomainError::invalid(
                    "rma.lines",
                    format!("duplicate return line for order line {:?}", l.order_line_id),
                ));
            }
        }

        let restocking_fee_bps = reason.default_restocking_bps();
        Ok(Self {
            rma_id,
            order_id,
            status: ReturnStatus::Requested,
            reason,
            note: None,
            lines,
            restocking_fee_bps,
            shipping_deduction: Money::zero(currency),
            requested_at,
            updated_at: requested_at,
        })
    }

    /// Set a customer/agent note.
    pub fn set_note(&mut self, note: impl Into<String>) {
        let n = note.into();
        self.note = if n.trim().is_empty() { None } else { Some(n) };
    }

    /// Override restocking fee bps (0..=10_000).
    pub fn set_restocking_fee_bps(&mut self, bps: i64) -> DomainResult<()> {
        if !(0..=10_000).contains(&bps) {
            return Err(DomainError::invalid(
                "rma.restocking_fee_bps",
                format!("must be 0..=10000, got {bps}"),
            ));
        }
        self.restocking_fee_bps = bps;
        Ok(())
    }

    /// Set shipping deduction. Must be same currency and non-negative.
    pub fn set_shipping_deduction(&mut self, amount: Money) -> DomainResult<()> {
        let currency = self.currency()?;
        if amount.currency != currency {
            return Err(DomainError::CurrencyMismatch {
                left: currency.code().into(),
                right: amount.currency.code().into(),
            });
        }
        if amount.minor < 0 {
            return Err(DomainError::invalid("rma.shipping_deduction", "must not be negative"));
        }
        self.shipping_deduction = amount;
        Ok(())
    }

    /// Currency of the request (from first line).
    pub fn currency(&self) -> DomainResult<Currency> {
        self.lines
            .first()
            .map(|l| l.unit_price.currency)
            .ok_or_else(|| DomainError::invalid("rma.lines", "empty return request"))
    }

    /// Transition status with basic validation.
    pub fn transition(&mut self, to: ReturnStatus, at: Timestamp) -> DomainResult<()> {
        if !can_transition_return(self.status, to) {
            return Err(DomainError::InvalidTransition {
                from: self.status.code().into(),
                to: to.code().into(),
            });
        }
        self.status = to;
        self.updated_at = at;
        Ok(())
    }

    /// Total quantity being returned.
    pub fn total_quantity(&self) -> i64 {
        self.lines.iter().map(|l| l.quantity).sum()
    }

    /// Validate against an order: line ids exist, quantities do not exceed order quantities,
    /// and SKUs/pricing match.
    pub fn validate_against_order(&self, order: &Order) -> DomainResult<()> {
        if self.order_id != order.id {
            return Err(DomainError::invalid(
                "rma.order_id",
                format!("RMA order {} does not match {}", self.order_id, order.id),
            ));
        }
        let currency = self.currency()?;
        if currency != order.currency {
            return Err(DomainError::CurrencyMismatch {
                left: order.currency.code().into(),
                right: currency.code().into(),
            });
        }
        for rl in &self.lines {
            let Some(ol) = order.line(&rl.order_line_id) else {
                return Err(DomainError::not_found("order_line", rl.order_line_id.clone()));
            };
            if rl.quantity > ol.quantity {
                return Err(DomainError::invalid(
                    "return_line.quantity",
                    format!(
                        "return qty {} exceeds ordered qty {} for line {}",
                        rl.quantity, ol.quantity, rl.order_line_id
                    ),
                ));
            }
            if rl.sku != ol.sku.to_string() {
                return Err(DomainError::invalid(
                    "return_line.sku",
                    format!(
                        "sku mismatch for line {}: return {}, order {}",
                        rl.order_line_id, rl.sku, ol.sku
                    ),
                ));
            }
            if rl.unit_price != ol.unit_price {
                return Err(DomainError::invalid(
                    "return_line.unit_price",
                    format!("unit price mismatch for line {}", rl.order_line_id),
                ));
            }
        }
        Ok(())
    }
}

/// Allowed return status transitions.
pub fn allowed_return_transitions(from: ReturnStatus) -> &'static [ReturnStatus] {
    match from {
        ReturnStatus::Requested => &[ReturnStatus::Approved, ReturnStatus::Rejected],
        ReturnStatus::Approved => &[ReturnStatus::InTransit, ReturnStatus::Received, ReturnStatus::Closed],
        ReturnStatus::Rejected => &[],
        ReturnStatus::InTransit => &[ReturnStatus::Received, ReturnStatus::Closed],
        ReturnStatus::Received => &[ReturnStatus::Refunded, ReturnStatus::Closed],
        ReturnStatus::Refunded => &[ReturnStatus::Closed],
        ReturnStatus::Closed => &[],
    }
}

/// Whether a return status transition is allowed.
pub fn can_transition_return(from: ReturnStatus, to: ReturnStatus) -> bool {
    allowed_return_transitions(from).contains(&to)
}

/// Computed refund breakdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundCalc {
    pub currency: Currency,
    /// Sum of gross line amounts (unit_price * qty).
    pub gross: Money,
    /// Sum of original line discounts.
    pub line_discount_total: Money,
    /// Net merchandise value before restocking fee.
    pub merchandise_net: Money,
    /// Restocking fee bps applied.
    pub restocking_fee_bps: i64,
    /// Restocking fee amount.
    pub restocking_fee: Money,
    /// Shipping deduction.
    pub shipping_deduction: Money,
    /// Final refundable amount (never negative; clamped at 0).
    pub refundable: Money,
}

/// Compute refund for a return request.
///
/// `restocking_fee_bps` is applied to `merchandise_net` (sum of line nets after
/// original line discounts). `shipping_deduction` is subtracted after restocking.
/// Final refundable is clamped to >= 0.
pub fn compute_refund(request: &ReturnRequest) -> DomainResult<RefundCalc> {
    let currency = request.currency()?;
    if !(0..=10_000).contains(&request.restocking_fee_bps) {
        return Err(DomainError::invalid(
            "rma.restocking_fee_bps",
            "must be 0..=10000",
        ));
    }
    if request.shipping_deduction.currency != currency {
        return Err(DomainError::CurrencyMismatch {
            left: currency.code().into(),
            right: request.shipping_deduction.currency.code().into(),
        });
    }
    if request.shipping_deduction.minor < 0 {
        return Err(DomainError::invalid("rma.shipping_deduction", "must not be negative"));
    }

    let mut gross_minor = 0i64;
    let mut disc_minor = 0i64;
    let mut net_minor = 0i64;
    for l in &request.lines {
        if l.unit_price.currency != currency {
            return Err(DomainError::CurrencyMismatch {
                left: currency.code().into(),
                right: l.unit_price.currency.code().into(),
            });
        }
        let gross = l.gross().minor;
        let net = l.gross().minor;
        gross_minor += gross;
        disc_minor += gross - net;
        net_minor += net;
    }

    let merchandise_net = Money::new(net_minor, currency);
    let restocking_fee = merchandise_net.apply_bps(request.restocking_fee_bps);
    let after_restock = (merchandise_net.minor - restocking_fee.minor).max(0);
    let refundable_minor = (after_restock - request.shipping_deduction.minor).max(0);

    Ok(RefundCalc {
        currency,
        gross: Money::new(gross_minor, currency),
        line_discount_total: Money::new(disc_minor, currency),
        merchandise_net,
        restocking_fee_bps: request.restocking_fee_bps,
        restocking_fee,
        shipping_deduction: request.shipping_deduction,
        refundable: Money::new(refundable_minor, currency),
    })
}

/// Build a return request from an order for specific (line_id, quantity) pairs,
/// using the order's captured prices. Restocking fee defaults from reason.
pub fn return_from_order(
    rma_id: impl Into<String>,
    order: &Order,
    reason: ReturnReason,
    items: &[(String, i64)],
    requested_at: Timestamp,
) -> DomainResult<ReturnRequest> {
    if items.is_empty() {
        return Err(DomainError::invalid("rma.items", "must contain at least one item"));
    }
    let mut lines = Vec::with_capacity(items.len());
    for (line_id, qty) in items {
        let ol = order
            .line(line_id)
            .ok_or_else(|| DomainError::not_found("order_line", line_id.clone()))?;
        lines.push(ReturnLine::from_order_line(ol, *qty)?);
    }
    let req = ReturnRequest::new(rma_id, order.id.clone(), reason, lines, requested_at, order.currency)?;
    req.validate_against_order(order)?;
    Ok(req)
}