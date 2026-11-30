//! depot-core: shared domain primitives for the depot warehouse & fulfillment service.
//!
//! Every other crate depends only on this one. Keep it small and stable.

pub mod clock;
pub mod error;
pub mod id;
pub mod money;
pub mod page;
pub mod validate;

pub use clock::{Clock, FixedClock, SystemClock, Timestamp};
pub use error::{DomainError, DomainResult};
pub use id::{IdSequence, CustomerId, Id, InvoiceId, LocationId, OrderId, ShipmentId, Sku, WarehouseId};
pub use money::{Currency, Money};
pub use page::{Page, PageRequest};
