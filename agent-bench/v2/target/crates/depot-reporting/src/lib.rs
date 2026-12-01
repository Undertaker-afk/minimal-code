//! # depot-reporting
//!
//! Analytics and reporting primitives for the depot warehouse & fulfillment service.
//!
//! This crate is intentionally self-contained: it depends only on [`depot_core`] and
//! `std`. All monetary values use [`depot_core::Money`] (never `f64` for money). All
//! time inputs are explicit [`depot_core::Timestamp`] values; logic never reads the
//! system clock.
//!
//! ## Module layout
//!
//! | Module | Responsibility |
//! | --- | --- |
//! | [`buckets`] | Time bucketing of [`Timestamp`] values into day/week-ISO/month buckets, bucket ranges, and gap filling for sparse series. |
//! | [`metrics`] | In-memory counter/gauge/histogram primitives with fixed bucket boundaries and percentile computation (p50/p90/p99) from sorted samples. |
//! | [`sales`] | Sales KPI aggregation from plain input records: revenue, AOV, units, conversion, return rate, grouped per time bucket. |
//! | [`classification`] | ABC/XYZ inventory classification: Pareto cumulative share for ABC, coefficient of variation for XYZ, combined matrix assignment. |
//! | [`forecast`] | Demand forecasting for non-money series: simple/weighted moving average, single and double exponential smoothing, and MAPE error. |
//! | [`cohort`] | Cohort retention table construction from acquisition/activity events with configurable period bucketing. |
//! | [`topn`] | Top-N selection with deterministic tie handling. |
//! | [`table`] | Plain-text and Markdown table rendering with column alignment and thousand-separated number formatting. |
//! | [`report`] | [`ReportService`] facade that composes the modules into named, ready-to-render reports. |
//!
//! ## Design notes
//!
//! - **Deterministic:** no randomness, no threads, no filesystem access.
//! - **Money safety:** revenue and other monetary aggregates are represented with
//!   [`Money`]; non-money quantities use `i64`, `u64`, or `f64` where the assignment
//!   explicitly permits it (forecasting/CV/MAPE).
//! - **Error handling:** fallible operations return [`depot_core::DomainResult`] and
//!   use [`depot_core::DomainError`] variants.
//! - **Public API:** types and functions are `pub` and documented so other crates can
//!   compose them without reaching into private internals.

pub mod buckets;
pub mod classification;
pub mod cohort;
pub mod forecast;
pub mod metrics;
pub mod report;
pub mod sales;
pub mod table;
pub mod topn;

pub use buckets::{Bucket, BucketGranularity, BucketRange, BucketSeries};
pub use classification::{AbcClass, AbcItem, AbcThresholds, XyzClass, XyzItem, XyzThresholds};
pub use cohort::{CohortCell, CohortPeriod, CohortRetentionTable, CohortRow};
pub use forecast::{ForecastError, ForecastResult, ForecastSeries};
pub use metrics::{Counter, Gauge, Histogram, HistogramSnapshot, Percentiles};
pub use report::{NamedReport, ReportFormat, ReportService};
pub use sales::{SalesBucketKpi, SalesInput, SalesKpiReport};
pub use table::{Alignment, Column, Table, TableCell, TableFormat};
pub use topn::{RankedItem, TopN};
