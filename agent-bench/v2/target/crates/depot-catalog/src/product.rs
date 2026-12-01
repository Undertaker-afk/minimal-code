//! Product model: lifecycle, physical attributes, typed attributes, SKU validation.

use crate::{DomainError, DomainResult, Id, Timestamp};
use std::cmp::Ordering;

/// Tag type for product identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProductId;

/// Weight in grams (alias for clarity in APIs).
pub type WeightGrams = u16;

/// Physical dimensions of a product (length, width, height in mm).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Dimensions {
    pub length_mm: u16,
    pub width_mm: u16,
    pub height_mm: u16,
}

impl Dimensions {
    pub const fn new(length_mm: u16, width_mm: u16, height_mm: u16) -> Self {
        Self {
            length_mm,
            width_mm,
            height_mm,
        }
    }

    pub fn volume_cubic_mm(self) -> u32 {
        self.length_mm as u32 * self.width_mm as u32 * self.height_mm as u32
    }
}

/// A product attribute value — free-form typed data attached to a product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeValue {
    Str(String),
    I64(i64),
    Bool(bool),
}

impl AttributeValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            AttributeValue::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            AttributeValue::I64(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            AttributeValue::Bool(v) => Some(*v),
            _ => None,
        }
    }
}

/// Lifecycle status of a product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProductStatus {
    Draft,
    Active,
    Discontinued,
}

impl Default for ProductStatus {
    fn default() -> Self {
        ProductStatus::Draft
    }
}

/// A SKU (Stock Keeping Unit) identifier — 3-32 chars of A-Z, 0-9 and '-',
/// not starting or ending with '-'.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sku(String);

impl Sku {
    pub fn new(raw: impl Into<String>) -> DomainResult<Sku> {
        let raw = raw.into();
        if raw.len() < 3 || raw.len() > 32 {
            return Err(DomainError::invalid(
                "sku",
                format!("length {}: must be 3-32 characters", raw.len()),
            ));
        }
        if raw.starts_with('-') || raw.ends_with('-') {
            return Err(DomainError::invalid("sku", format!("leading/trailing dash: {raw:?}")));
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(DomainError::invalid("sku", format!("bad chars: {raw:?}")));
        }
        Ok(Sku(raw))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Sku {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> String {
        sku.0
    }
}

/// Core product entity.
#[derive(Debug, Clone)]
pub struct Product {
    pub id: Id<ProductId>,
    pub sku: Sku,
    pub name: String,
    pub description: Option<String>,
    pub status: ProductStatus,
    pub attributes: Vec<(String, AttributeValue)>,
    pub dimensions: Dimensions,
    pub weight_grams: WeightGrams,
    pub category_ids: Vec<crate::category::CategoryId>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub discontinued_at: Option<Timestamp>,
}

impl Product {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: Id<ProductId>,
        sku: Sku,
        name: impl Into<String>,
        description: Option<impl Into<String>>,
        status: ProductStatus,
        attributes: Vec<(String, AttributeValue)>,
        dimensions: Dimensions,
        weight_grams: WeightGrams,
        now: Timestamp,
    ) -> DomainResult<Product> {
        let name = name.into();
        let desc = description.map(|d| d.into());
        if name.trim().is_empty() {
            return Err(DomainError::invalid("name", "must not be empty"));
        }
        if desc.as_ref().is_some_and(|d| d.trim().is_empty()) {
            return Err(DomainError::invalid("description", "must not be empty if provided"));
        }
        if weight_grams == 0 {
            return Err(DomainError::invalid("weight_grams", "must be > 0"));
        }
        Ok(Product {
            id,
            sku,
            name,
            description: desc,
            status,
            attributes,
            dimensions,
            weight_grams,
            category_ids: Vec::new(),
            created_at: now,
            updated_at: now,
            discontinued_at: None,
        })
    }

    pub fn activate(&mut self, now: Timestamp) -> DomainResult<()> {
        match self.status {
            ProductStatus::Draft => {
                self.status = ProductStatus::Active;
                self.updated_at = now;
                Ok(())
            }
            ProductStatus::Active => Err(DomainError::invalid(
                "status",
                "invalid transition: Active -> Active",
            )),
            ProductStatus::Discontinued => Err(DomainError::invalid(
                "status",
                "invalid transition: Discontinued -> Active",
            )),
        }
    }

    pub fn discontinue(&mut self, now: Timestamp) -> DomainResult<()> {
        match self.status {
            ProductStatus::Active => {
                self.status = ProductStatus::Discontinued;
                self.discontinued_at = Some(now);
                self.updated_at = now;
                Ok(())
            }
            ProductStatus::Draft => Err(DomainError::invalid(
                "status",
                "invalid transition: Draft -> Discontinued",
            )),
            ProductStatus::Discontinued => Err(DomainError::invalid(
                "status",
                "invalid transition: Discontinued -> Discontinued",
            )),
        }
    }

    pub fn is_active(&self) -> bool {
        self.status == ProductStatus::Active
    }

    pub fn is_discontinued(&self) -> bool {
        self.status == ProductStatus::Discontinued
    }

    pub fn set_name(&mut self, new_name: impl Into<String>, now: Timestamp) -> DomainResult<()> {
        let name = new_name.into();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("name", "must not be empty"));
        }
        self.name = name;
        self.updated_at = now;
        Ok(())
    }

    pub fn add_attribute(&mut self, key: impl Into<String>, value: AttributeValue, now: Timestamp) {
        let key = key.into();
        if let Some(pos) = self.attributes.iter().position(|(k, _)| k == &key) {
            self.attributes[pos].1 = value;
        } else {
            self.attributes.push((key, value));
        }
        self.updated_at = now;
    }

    pub fn get_attribute(&self, key: &str) -> Option<&AttributeValue> {
        self.attributes.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn add_category(&mut self, cat_id: crate::category::CategoryId, now: Timestamp) {
        if !self.category_ids.contains(&cat_id) {
            self.category_ids.push(cat_id);
        }
        self.updated_at = now;
    }

    pub fn remove_category(&mut self, cat_id: crate::category::CategoryId, now: Timestamp) {
        if let Some(pos) = self.category_ids.iter().position(|&c| c == cat_id) {
            self.category_ids.remove(pos);
        }
        self.updated_at = now;
    }

    pub fn has_category(&self, cat_id: crate::category::CategoryId) -> bool {
        self.category_ids.contains(&cat_id)
    }

    pub fn categories(&self) -> &[crate::category::CategoryId] {
        &self.category_ids
    }
}

impl PartialEq for Product {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Product {}

impl PartialOrd for Product {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Product {
    fn cmp(&self, other: &Self) -> Ordering {
        self.id.to_string().cmp(&other.id.to_string())
    }
}
