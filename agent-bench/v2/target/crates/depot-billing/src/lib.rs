//! # depot-billing
//!
//! Billing and accounting for the `depot` warehouse & fulfillment workspace.
//!
//! The crate covers the full commercial lifecycle from invoice issuance to
//! accounting reports. All monetary amounts are represented with
//! [`depot_core::Money`] (minor units, never `f64`), timestamps come from
//! [`depot_core::Timestamp`]/[`depot_core::Clock`], and fallible operations
//! return [`depot_core::DomainResult`] with [`depot_core::DomainError`].
//!
//! ## Module structure
//!
//! - [`invoice`] — invoice model, line items, yearly invoice numbering
//!   (`INV-YYYY-NNNNNN`), issue/void lifecycle, and credit-note creation.
//! - [`tax`] — VAT engine: rates by country and product tax class, B2B EU
//!   reverse-charge handling with VAT id validation, inclusive/exclusive price
//!   modes, and per-line/per-invoice rounding.
//! - [`currency`] — FX rate table keyed by as-of [`Timestamp`], deterministic
//!   conversion with basis-point rounding.
//! - [`payment`] — payment records, partial payments, allocation to oldest open
//!   invoices first, and customer credit from overpayments.
//! - [`dunning`] — overdue detection by due date, reminder levels with fees,
//!   and escalation schedules.
//! - [`ledger`] — double-entry accounts, balanced journal entries, trial balance,
//!   and account statements.
//! - [`report`] — revenue reports by period/month bucket and by currency, plus
//!   RFC4180-style CSV export for invoices.
//! - [`service`] — [`BillingService`] facade orchestrating numbering, invoices,
//!   payments, dunning, ledger posting, and reporting.
//!
//! ## Design notes
//!
//! - No randomness, no wall-clock reads in domain logic; callers pass timestamps
//!   or clocks explicitly.
//! - Invoice numbering is deterministic and scoped by calendar year.
//! - Journal entries reject unbalanced postings at construction time.
//! - CSV export quotes fields when required and escapes embedded quotes.

pub mod currency;
pub mod dunning;
pub mod invoice;
pub mod ledger;
pub mod payment;
pub mod report;
pub mod service;
pub mod tax;

pub use currency::{ExchangeRate, FxRateTable};
pub use dunning::{DunningLevel, DunningNotice, DunningPolicy, ReminderLevel};
pub use invoice::{
    CreditNote, Invoice, InvoiceLine, InvoiceLineInput, InvoiceNumber, InvoiceNumberGenerator,
    InvoiceStatus, TaxMode,
};
pub use ledger::{Account, AccountKind, JournalEntry, JournalLine, Ledger, PostingSide, TrialBalanceRow};
pub use payment::{Allocation, CustomerCredit, Payment, PaymentAllocationResult};
pub use report::{InvoiceCsvExporter, RevenueBucket, RevenueReport};
pub use service::BillingService;
pub use tax::{PriceMode, RoundingMode, TaxClass, TaxComputation, TaxEngine, TaxLine, TaxRule};
