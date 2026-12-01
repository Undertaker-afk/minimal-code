//! Core order model types: `Order`, `OrderLine`, `CustomerAddress`.

use std::collections::BTreeMap;
use std::fmt;

use depot_core::{Currency, CustomerId, DomainError, DomainResult, Money, OrderId, Sku, Timestamp, WarehouseId};
use crate::state::{OrderState, OrderTransition};

/// A postal address for the customer (billing or shipping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerAddress {
    /// Recipient name (person or business).
    pub name: String,
    /// Street line 1.
    pub line1: String,
    /// Street line 2 (optional).
    pub line2: Option<String>,
    /// City/town.
    pub city: String,
    /// State/province/region (optional, varies by country).
    pub region: Option<String>,
    /// Postal/ZIP code.
    pub postal_code: String,
    /// ISO 3166-1 alpha-2 country code, e.g. "US", "DE".
    pub country: String,
}

impl CustomerAddress {
    /// Create a new address, validating required fields are non-empty and
    /// `country` is a 2-letter uppercase code.
    pub fn new(
        name: impl Into<String>,
        line1: impl Into<String>,
        line2: Option<String>,
        city: impl Into<String>,
        region: Option<String>,
        postal_code: impl Into<String>,
        country: impl Into<String>,
    ) -> DomainResult<Self> {
        let name = name.into();
        let line1 = line1.into();
        let city = city.into();
        let postal_code = postal_code.into();
        let country = country.into().trim().to_ascii_uppercase();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("address.name", "must not be empty"));
        }
        if line1.trim().is_empty() {
            return Err(DomainError::invalid("address.line1", "must not be empty"));
        }
        if city.trim().is_empty() {
            return Err(DomainError::invalid("address.city", "must not be empty"));
        }
        if postal_code.trim().is_empty() {
            return Err(DomainError::invalid("address.postal_code", "must not be empty"));
        }
        if country.len() != 2 || !country.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(DomainError::invalid(
                "address.country",
                "must be a 2-letter ISO 3166-1 alpha-2 code",
            ));
        }
        Ok(Self {
            name,
            line1,
            line2: line2.filter(|s| !s.trim().is_empty()),
            city,
            region: region.filter(|s| !s.trim().is_empty()),
            postal_code,
            country,
        })
    }

    /// Single-line summary suitable for logs/display.
    pub fn single_line(&self) -> String {
        let mut parts = vec![self.line1.as_str()];
        if let Some(l2) = &self.line2 {
            parts.push(l2.as_str());
        }
        parts.push(self.city.as_str());
        if let Some(r) = &self.region {
            parts.push(r.as_str());
        }
        parts.push(self.postal_code.as_str());
        parts.push(self.country.as_str());
        parts.join(", ")
    }
}

impl fmt::Display for CustomerAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.single_line())
    }
}

/// Category used for tax-rate lookup (bps per category).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaxCategory {
    /// Standard rated goods.
    Standard,
    /// Reduced rate (food, books, etc. depending on jurisdiction).
    Reduced,
    /// Zero rated / exempt.
    Exempt,
}

impl TaxCategory {
    /// Parse from a case-insensitive string.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "standard" | "std" => Ok(TaxCategory::Standard),
            "reduced" | "red" => Ok(TaxCategory::Reduced),
            "exempt" | "zero" | "none" => Ok(TaxCategory::Exempt),
            other => Err(DomainError::invalid(
                "tax_category",
                format!("unknown tax category {other:?}"),
            )),
        }
    }

    /// Canonical string label.
    pub fn as_str(self) -> &'static str {
        match self {
            TaxCategory::Standard => "standard",
            TaxCategory::Reduced => "reduced",
            TaxCategory::Exempt => "exempt",
        }
    }
}

impl fmt::Display for TaxCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single line on an order.
///
/// `unit_price` is the pre-discount price for one unit. `line_discount_bps`
/// applies to the line subtotal (unit_price * qty). `tax_category` selects
/// the tax rate from the order's tax table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderLine {
    /// Stable line identifier within the order (1-based or any unique string).
    pub line_id: String,
    /// SKU being ordered.
    pub sku: Sku,
    /// Human-readable description captured at order time.
    pub description: String,
    /// Quantity ordered; must be > 0.
    pub quantity: i64,
    /// Unit price in minor units of the order currency.
    pub unit_price: Money,
    /// Discount in basis points applied to the line subtotal (0..=10_000).
    pub line_discount_bps: i64,
    /// Tax category for this line.
    pub tax_category: TaxCategory,
    /// Optional warehouse preference / allocation hint.
    pub preferred_warehouse: Option<WarehouseId>,
    /// Arbitrary metadata tags (e.g. "gift", "hazmat").
    pub tags: Vec<String>,
}

impl OrderLine {
    /// Construct and validate a line.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        line_id: impl Into<String>,
        sku: Sku,
        description: impl Into<String>,
        quantity: i64,
        unit_price: Money,
        line_discount_bps: i64,
        tax_category: TaxCategory,
    ) -> DomainResult<Self> {
        let line_id = line_id.into();
        let description = description.into();
        if line_id.trim().is_empty() {
            return Err(DomainError::invalid("line.line_id", "must not be empty"));
        }
        if quantity <= 0 {
            return Err(DomainError::invalid(
                "line.quantity",
                format!("must be > 0, got {quantity}"),
            ));
        }
        if unit_price.minor < 0 {
            return Err(DomainError::invalid("line.unit_price", "must not be negative"));
        }
        if !(0..=10_000).contains(&line_discount_bps) {
            return Err(DomainError::invalid(
                "line.line_discount_bps",
                format!("must be 0..=10000, got {line_discount_bps}"),
            ));
        }
        if description.trim().is_empty() {
            return Err(DomainError::invalid("line.description", "must not be empty"));
        }
        Ok(Self {
            line_id,
            sku,
            description,
            quantity,
            unit_price,
            line_discount_bps,
            tax_category,
            preferred_warehouse: None,
            tags: Vec::new(),
        })
    }

    /// Builder: set preferred warehouse.
    pub fn with_preferred_warehouse(mut self, wh: WarehouseId) -> Self {
        self.preferred_warehouse = Some(wh);
        self
    }

    /// Builder: add a tag.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        let t = tag.into();
        if !t.trim().is_empty() && !self.tags.iter().any(|x| x == &t) {
            self.tags.push(t);
        }
        self
    }

    /// Gross line amount before discounts/tax: `unit_price * quantity`.
    pub fn gross(&self) -> Money {
        self.unit_price.times(self.quantity)
    }

    /// Discount amount on this line (positive value).
    pub fn discount_amount(&self) -> Money {
        self.gross().apply_bps(self.line_discount_bps)
    }

    /// Net after line discount, before tax.
    pub fn net_before_tax(&self) -> Money {
        let gross = self.gross();
        let disc = self.discount_amount();
        // checked_sub cannot fail because same currency is guaranteed by construction.
        gross.checked_sub(disc).unwrap_or(gross)
    }
}

/// The order aggregate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// Unique order identifier.
    pub id: OrderId,
    /// Customer placing the order.
    pub customer_id: CustomerId,
    /// Currency for all monetary amounts on the order.
    pub currency: Currency,
    /// Billing address.
    pub billing_address: CustomerAddress,
    /// Shipping address.
    pub shipping_address: CustomerAddress,
    /// Order lines.
    pub lines: Vec<OrderLine>,
    /// Current state.
    pub state: OrderState,
    /// Full transition history, oldest first.
    pub history: Vec<OrderTransition>,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
    /// Order-level discount in bps applied to the sum of line nets before tax.
    pub order_discount_bps: i64,
    /// Optional customer note.
    pub note: Option<String>,
    /// Free-form metadata.
    pub metadata: BTreeMap<String, String>,
}

impl Order {
    /// Create a new Draft order with no lines.
    pub fn new(
        id: OrderId,
        customer_id: CustomerId,
        currency: Currency,
        billing_address: CustomerAddress,
        shipping_address: CustomerAddress,
        created_at: Timestamp,
    ) -> DomainResult<Self> {
        Ok(Self {
            id,
            customer_id,
            currency,
            billing_address,
            shipping_address,
            lines: Vec::new(),
            state: OrderState::Draft,
            history: Vec::new(),
            created_at,
            updated_at: created_at,
            order_discount_bps: 0,
            note: None,
            metadata: BTreeMap::new(),
        })
    }

    /// Set order-level discount bps (0..=10_000). Only meaningful before placement
    /// in typical flows, but not restricted here; caller enforces policy.
    pub fn set_order_discount_bps(&mut self, bps: i64) -> DomainResult<()> {
        if !(0..=10_000).contains(&bps) {
            return Err(DomainError::invalid(
                "order.order_discount_bps",
                format!("must be 0..=10000, got {bps}"),
            ));
        }
        self.order_discount_bps = bps;
        Ok(())
    }

    /// Set a customer note.
    pub fn set_note(&mut self, note: impl Into<String>) {
        let n = note.into();
        self.note = if n.trim().is_empty() { None } else { Some(n) };
    }

    /// Insert metadata entry.
    pub fn set_metadata(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.metadata.insert(key.into(), value.into());
    }

    /// Add a line. Currency must match the order.
    pub fn add_line(&mut self, line: OrderLine) -> DomainResult<()> {
        if line.unit_price.currency != self.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: line.unit_price.currency.code().into(),
            });
        }
        if self.lines.iter().any(|l| l.line_id == line.line_id) {
            return Err(DomainError::invalid(
                "line.line_id",
                format!("duplicate line_id {:?}", line.line_id),
            ));
        }
        self.lines.push(line);
        Ok(())
    }

    /// Find a line by id.
    pub fn line(&self, line_id: &str) -> Option<&OrderLine> {
        self.lines.iter().find(|l| l.line_id == line_id)
    }

    /// Mutable line lookup.
    pub fn line_mut(&mut self, line_id: &str) -> Option<&mut OrderLine> {
        self.lines.iter_mut().find(|l| l.line_id == line_id)
    }

    /// Remove a line by id, returning it if present.
    pub fn remove_line(&mut self, line_id: &str) -> Option<OrderLine> {
        if let Some(pos) = self.lines.iter().position(|l| l.line_id == line_id) {
            Some(self.lines.remove(pos))
        } else {
            None
        }
    }

    /// Total quantity across all lines.
    pub fn total_quantity(&self) -> i64 {
        self.lines.iter().map(|l| l.quantity).sum()
    }

    /// Whether the order has no lines.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Apply a state transition, recording history and updating timestamps.
    pub fn transition(&mut self, to: OrderState, at: Timestamp, reason: impl Into<String>) -> DomainResult<()> {
        let tr = OrderTransition::new(self.state, to, at, reason)?;
        self.state = to;
        self.updated_at = at;
        self.history.push(tr);
        Ok(())
    }

    /// Validate structural invariants (currency consistency, non-negative amounts, etc.).
    pub fn validate(&self) -> DomainResult<()> {
        if self.order_discount_bps < 0 || self.order_discount_bps > 10_000 {
            return Err(DomainError::invalid(
                "order.order_discount_bps",
                "must be 0..=10000",
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for l in &self.lines {
            if l.unit_price.currency != self.currency {
                return Err(DomainError::CurrencyMismatch {
                    left: self.currency.code().into(),
                    right: l.unit_price.currency.code().into(),
                });
            }
            if !seen.insert(l.line_id.clone()) {
                return Err(DomainError::invalid(
                    "line.line_id",
                    format!("duplicate line_id {:?}", l.line_id),
                ));
            }
            if l.quantity <= 0 {
                return Err(DomainError::invalid("line.quantity", "must be > 0"));
            }
        }
        Ok(())
    }
}