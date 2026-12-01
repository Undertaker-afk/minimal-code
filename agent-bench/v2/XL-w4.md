# Worker w4 — crate `depot-billing`

Your crate: `target/crates/depot-billing/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Billing & accounting. Modules: invoice model (Invoice, lines, numbering with yearly sequence like INV-2026-000123, issue/void/credit-note), tax engine (VAT rates per country and product tax class, reverse charge for B2B EU with VAT id, inclusive vs exclusive prices, per-line vs per-invoice rounding modes), currency conversion (rate table with as-of Timestamps, conversion with bps rounding), payments (payment records, partial payments, allocation of payments to oldest open invoices first, overpayment as customer credit), dunning (overdue detection by due date, reminder levels with fees, escalation schedule), double-entry ledger (accounts, journal entries that must balance, trial balance, account statement), revenue reports (by period/month buckets, by currency), CSV export of invoices with proper quoting/escaping, and a BillingService facade.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
