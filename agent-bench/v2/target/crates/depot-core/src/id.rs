use std::fmt;
use std::marker::PhantomData;

/// A typed string identifier. `Id<Order>` and `Id<Customer>` cannot be mixed up.
pub struct Id<T> {
    raw: String,
    _kind: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    pub fn new(raw: impl Into<String>) -> Self {
        Id { raw: raw.into(), _kind: PhantomData }
    }
    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        Id::new(self.raw.clone())
    }
}
impl<T> PartialEq for Id<T> {
    fn eq(&self, o: &Self) -> bool {
        self.raw == o.raw
    }
}
impl<T> Eq for Id<T> {}
impl<T> PartialOrd for Id<T> {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl<T> Ord for Id<T> {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.raw.cmp(&o.raw)
    }
}
impl<T> std::hash::Hash for Id<T> {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.raw.hash(h)
    }
}
impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.raw)
    }
}
impl<T> fmt::Display for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}
impl<T> From<&str> for Id<T> {
    fn from(s: &str) -> Self {
        Id::new(s)
    }
}

pub enum OrderTag {}
pub enum CustomerTag {}
pub enum WarehouseTag {}
pub enum LocationTag {}
pub enum ShipmentTag {}
pub enum InvoiceTag {}
pub enum SkuTag {}

pub type OrderId = Id<OrderTag>;
pub type CustomerId = Id<CustomerTag>;
pub type WarehouseId = Id<WarehouseTag>;
pub type LocationId = Id<LocationTag>;
pub type ShipmentId = Id<ShipmentTag>;
pub type InvoiceId = Id<InvoiceTag>;
pub type Sku = Id<SkuTag>;

/// Deterministic sequential id generator, e.g. `ORD-000001`.
#[derive(Debug, Clone)]
pub struct IdSequence {
    prefix: String,
    next: u64,
}

impl IdSequence {
    pub fn new(prefix: impl Into<String>) -> Self {
        IdSequence { prefix: prefix.into(), next: 1 }
    }
    pub fn next_raw(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        format!("{}-{:06}", self.prefix, n)
    }
    pub fn next_id<T>(&mut self) -> Id<T> {
        Id::new(self.next_raw())
    }
}
