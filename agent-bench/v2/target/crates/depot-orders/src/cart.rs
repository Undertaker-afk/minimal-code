//! Shopping cart: add/remove/update quantities, merge carts, and compute line totals.
//!
//! Carts are mutable pre-order containers. They can be converted into an
//! `Order` draft by the caller once checkout begins.

use std::collections::BTreeMap;

use depot_core::{Currency, CustomerId, DomainError, DomainResult, Money, Sku, WarehouseId};

use crate::model::TaxCategory;

/// A line item in a cart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CartItem {
    /// SKU being purchased.
    pub sku: Sku,
    /// Human-readable description.
    pub description: String,
    /// Quantity; must be > 0.
    pub quantity: i64,
    /// Unit price in cart currency.
    pub unit_price: Money,
    /// Line discount in basis points (0..=10_000).
    pub line_discount_bps: i64,
    /// Tax category for rate lookup.
    pub tax_category: TaxCategory,
    /// Optional preferred warehouse.
    pub preferred_warehouse: Option<WarehouseId>,
    /// Metadata tags.
    pub tags: Vec<String>,
}

impl CartItem {
    /// Create and validate a cart item.
    pub fn new(
        sku: Sku,
        description: impl Into<String>,
        quantity: i64,
        unit_price: Money,
        line_discount_bps: i64,
        tax_category: TaxCategory,
    ) -> DomainResult<Self> {
        let description = description.into();
        if quantity <= 0 {
            return Err(DomainError::invalid(
                "cart_item.quantity",
                format!("must be > 0, got {quantity}"),
            ));
        }
        if unit_price.minor < 0 {
            return Err(DomainError::invalid(
                "cart_item.unit_price",
                "must not be negative",
            ));
        }
        if !(0..=10_000).contains(&line_discount_bps) {
            return Err(DomainError::invalid(
                "cart_item.line_discount_bps",
                format!("must be 0..=10000, got {line_discount_bps}"),
            ));
        }
        if description.trim().is_empty() {
            return Err(DomainError::invalid(
                "cart_item.description",
                "must not be empty",
            ));
        }
        Ok(Self {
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

    /// Builder: add tag.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        let t = tag.into();
        if !t.trim().is_empty() && !self.tags.iter().any(|x| x == &t) {
            self.tags.push(t);
        }
        self
    }

    /// Gross amount before discounts: `unit_price * quantity`.
    pub fn gross(&self) -> Money {
        self.unit_price.times(self.quantity)
    }

    /// Discount amount (positive).
    pub fn discount_amount(&self) -> Money {
        self.gross().apply_bps(self.line_discount_bps)
    }

    /// Net before tax.
    pub fn net_before_tax(&self) -> Money {
        let gross = self.gross();
        let disc = self.discount_amount();
        gross.checked_sub(disc).unwrap_or(gross)
    }

    /// Merge another item into this one. Quantities are summed; pricing/discounts
    /// from `self` are preserved (the existing cart line wins). Metadata from
    /// `other` is merged additively.
    pub fn merge_from(&mut self, other: &CartItem) -> DomainResult<()> {
        if self.sku != other.sku {
            return Err(DomainError::invalid(
                "cart_item.merge",
                "cannot merge items with different SKUs",
            ));
        }
        if self.unit_price.currency != other.unit_price.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.unit_price.currency.code().into(),
                right: other.unit_price.currency.code().into(),
            });
        }
        self.quantity = self
            .quantity
            .checked_add(other.quantity)
            .ok_or_else(|| DomainError::invalid("cart_item.quantity", "quantity overflow"))?;
        for t in &other.tags {
            if !self.tags.iter().any(|x| x == t) {
                self.tags.push(t.clone());
            }
        }
        if self.preferred_warehouse.is_none() {
            self.preferred_warehouse = other.preferred_warehouse.clone();
        }
        Ok(())
    }
}

/// A shopping cart for a customer in a single currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cart {
    /// Optional customer owner (guest carts may be anonymous).
    pub customer_id: Option<CustomerId>,
    /// Currency for all items in the cart.
    pub currency: Currency,
    /// Line items keyed by SKU string for stable lookup.
    items: Vec<CartItem>,
    /// Cart-level metadata.
    pub metadata: BTreeMap<String, String>,
}

impl Cart {
    /// Create an empty cart.
    pub fn new(currency: Currency) -> Self {
        Self {
            customer_id: None,
            currency,
            items: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Create an empty cart for a customer.
    pub fn for_customer(customer_id: CustomerId, currency: Currency) -> Self {
        Self {
            customer_id: Some(customer_id),
            currency,
            items: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Number of distinct line items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the cart has no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// All items.
    pub fn items(&self) -> &[CartItem] {
        &self.items
    }

    /// Mutable access to items.
    pub fn items_mut(&mut self) -> &mut [CartItem] {
        &mut self.items
    }

    /// Find an item by SKU.
    pub fn get(&self, sku: &Sku) -> Option<&CartItem> {
        self.items.iter().find(|i| &i.sku == sku)
    }

    /// Mutable lookup by SKU.
    pub fn get_mut(&mut self, sku: &Sku) -> Option<&mut CartItem> {
        self.items.iter_mut().find(|i| &i.sku == sku)
    }

    /// Add an item. If an item with the same SKU exists, quantities are merged
    /// (existing pricing/discount wins). Currency must match cart.
    pub fn add_item(&mut self, item: CartItem) -> DomainResult<()> {
        if item.unit_price.currency != self.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: item.unit_price.currency.code().into(),
            });
        }
        if let Some(existing) = self.items.iter_mut().find(|i| i.sku == item.sku) {
            existing.merge_from(&item)?;
        } else {
            self.items.push(item);
        }
        Ok(())
    }

    /// Add or increment by SKU with explicit price/description. If the SKU
    /// exists, only quantity is incremented and the existing unit price is kept.
    pub fn add_sku(
        &mut self,
        sku: Sku,
        description: impl Into<String>,
        quantity: i64,
        unit_price: Money,
        tax_category: TaxCategory,
    ) -> DomainResult<()> {
        let item = CartItem::new(sku, description, quantity, unit_price, 0, tax_category)?;
        self.add_item(item)
    }

    /// Update quantity for a SKU. Setting quantity to 0 removes the item.
    /// Negative quantities are rejected.
    pub fn update_qty(&mut self, sku: &Sku, quantity: i64) -> DomainResult<()> {
        if quantity < 0 {
            return Err(DomainError::invalid(
                "cart_item.quantity",
                format!("must be >= 0, got {quantity}"),
            ));
        }
        let Some(pos) = self.items.iter().position(|i| &i.sku == sku) else {
            return Err(DomainError::not_found("cart_item", sku.to_string()));
        };
        if quantity == 0 {
            self.items.remove(pos);
        } else {
            self.items[pos].quantity = quantity;
        }
        Ok(())
    }

    /// Remove an item by SKU. Returns the removed item if present.
    pub fn remove_item(&mut self, sku: &Sku) -> Option<CartItem> {
        if let Some(pos) = self.items.iter().position(|i| &i.sku == sku) {
            Some(self.items.remove(pos))
        } else {
            None
        }
    }

    /// Clear all items.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Total quantity across all items.
    pub fn total_quantity(&self) -> i64 {
        self.items.iter().map(|i| i.quantity).sum()
    }

    /// Gross subtotal before discounts and tax.
    pub fn gross_subtotal(&self) -> DomainResult<Money> {
        Money::sum(self.currency, self.items.iter().map(|i| i.gross()))
    }

    /// Total line discounts.
    pub fn line_discount_total(&self) -> DomainResult<Money> {
        Money::sum(self.currency, self.items.iter().map(|i| i.discount_amount()))
    }

    /// Net subtotal after line discounts, before order discounts and tax.
    pub fn net_subtotal(&self) -> DomainResult<Money> {
        Money::sum(self.currency, self.items.iter().map(|i| i.net_before_tax()))
    }

    /// Merge another cart into this one. All items are added; same-SKU items
    /// have quantities merged with existing pricing winning. Currencies must match.
    /// The other cart is not modified.
    pub fn merge_from(&mut self, other: &Cart) -> DomainResult<()> {
        if self.currency != other.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: other.currency.code().into(),
            });
        }
        for item in &other.items {
            self.add_item(item.clone())?;
        }
        for (k, v) in &other.metadata {
            self.metadata
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
        if self.customer_id.is_none() {
            self.customer_id = other.customer_id.clone();
        }
        Ok(())
    }

    /// Consume this cart and another, producing a merged cart. Currency of `self` wins.
    pub fn merged_with(mut self, other: &Cart) -> DomainResult<Self> {
        self.merge_from(other)?;
        Ok(self)
    }

    /// Set metadata entry.
    pub fn set_metadata(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.metadata.insert(key.into(), value.into());
    }
}