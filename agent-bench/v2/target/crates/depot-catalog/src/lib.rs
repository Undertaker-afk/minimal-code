//! # depot-catalog
//!
//! Product catalog crate for the `depot` warehouse & fulfillment workspace.
//! Depends only on [`depot_core`] and `std`.
//!
//! ## Module structure
//!
//! - [`product`] — Core product model: [`product::Product`], [`product::ProductStatus`]
//!   lifecycle (`Draft -> Active -> Discontinued`), physical [`product::Dimensions`] and
//!   weight, free-form typed [`product::AttributeValue`] attributes, and SKU validation.
//! - [`category`] — Hierarchical category tree with parent/child links, materialized
//!   [`category::CategoryPath`], and cycle-safe moves.
//! - [`variant`] — Option axes (size/color/...) and deterministic variant matrix
//!   generation producing concrete SKU combinations.
//! - [`pricing`] — Price lists per currency, tiered/volume prices, customer-group
//!   overrides, [`depot_core::Timestamp`] validity windows, and deterministic price
//!   resolution order.
//! - [`promotion`] — Promotion rules (percentage, fixed, buy-X-get-Y) with minimum
//!   subtotal guards, stacking modes, and application against cart-like line items.
//! - [`search`] — Lightweight tokenizer, in-memory inverted index, filters by
//!   category/price/attribute, sorting, and paged results via [`depot_core::Page`].
//! - [`slug`] — Deterministic slug generation and uniqueness helpers.
//! - [`import`] — Row-oriented catalog import validation producing per-row errors
//!   alongside accepted products.
//! - [`service`] — [`service::CatalogService`] facade tying products, categories,
//!   variants, pricing, promotions, search, and import together behind one API.
//!
//! ## Design notes
//!
//! - All monetary values use [`depot_core::Money`]; no floating-point money.
//! - Fallible operations return [`depot_core::DomainResult`] / [`depot_core::DomainError`].
//! - Time-dependent logic accepts a [`depot_core::Timestamp`] or `&dyn depot_core::Clock`;
//!   no real-time or randomness in business logic.
//! - Identifiers use [`depot_core::Id<T>`] with crate-local tag types where depot-core
//!   does not provide a specific id.

#![forbid(unsafe_code)]
#![deny(dead_code)]

pub mod category;
pub mod import;
pub mod pricing;
pub mod product;
pub mod promotion;
pub mod search;
pub mod service;
pub mod slug;
pub mod variant;

pub use category::{Category, CategoryId, CategoryPath, CategoryTree};
pub use import::{ImportError, ImportReport, ImportRow};
pub use pricing::{PriceList, PriceTag};
pub use product::{AttributeValue, Dimensions, Product, ProductId, ProductStatus, Sku, WeightGrams};
pub use promotion::{ApplicableOn, CartLine, Promotion, PromotionApplication, PromotionEngine, PromotionType, Stacking};
pub use search::{CatalogIndex, SearchFilter, SearchQuery, SearchResult, SearchSort};
pub use service::CatalogService;
pub use slug::SlugGenerator;
pub use variant::{OptionAxis, Variant, VariantGenerator};

pub use depot_core::{Clock, Currency, DomainError, DomainResult, FixedClock, Id, Money, Page, PageRequest, Timestamp};
