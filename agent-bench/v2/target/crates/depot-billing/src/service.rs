//! BillingService facade.
//!
//! Orchestrates invoice issuance, payments, dunning, ledger posting, and
//! reporting through a single deterministic in-memory service.

use crate::currency::FxRateTable;
use crate::dunning::{evaluate_dunning, DunningNotice, DunningPolicy};
use crate::invoice::{
    create_credit_note, issue_invoice, CreditNote, Invoice, InvoiceNumberGenerator,
    IssueInvoiceRequest,
};
use crate::ledger::{Account, JournalEntry, JournalLine, Ledger, TrialBalanceRow};
use crate::payment::{allocate_payment, CustomerCredit, Payment, PaymentAllocationResult};
use crate::report::{InvoiceCsvExporter, RevenueReport};
use crate::tax::TaxEngine;
use depot_core::{Currency, DomainError, DomainResult, InvoiceId, Money, Timestamp};
use std::collections::BTreeMap;

/// Configuration for standard ledger account codes used by the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillingAccountCodes {
    /// Accounts receivable (asset).
    pub accounts_receivable: String,
    /// Revenue account (credit-normal).
    pub revenue: String,
    /// Tax payable (liability).
    pub tax_payable: String,
    /// Cash/bank (asset).
    pub cash: String,
    /// Customer credit / unearned revenue liability.
    pub customer_credit: String,
}

impl Default for BillingAccountCodes {
    fn default() -> Self {
        Self {
            accounts_receivable: "1100".into(),
            revenue: "4000".into(),
            tax_payable: "2200".into(),
            cash: "1000".into(),
            customer_credit: "2300".into(),
        }
    }
}

/// Billing service facade.
///
/// The service owns invoices, payments, credits, FX rates, tax rules, dunning
/// policy, and a double-entry ledger. It is intentionally in-memory and
/// deterministic: callers provide ids/timestamps and the service does no I/O.
#[derive(Debug, Clone)]
pub struct BillingService {
    tax_engine: TaxEngine,
    fx_rates: FxRateTable,
    dunning_policy: DunningPolicy,
    account_codes: BillingAccountCodes,
    ledger: Ledger,
    invoice_numbers: InvoiceNumberGenerator,
    invoices: BTreeMap<String, Invoice>,
    payments: BTreeMap<String, Payment>,
    credits: BTreeMap<String, CustomerCredit>,
    credit_notes: BTreeMap<String, CreditNote>,
    next_journal_seq: u64,
}

impl BillingService {
    /// Creates a new service with default EUR dunning policy and default ledger
    /// accounts in EUR.
    pub fn new(currency: Currency) -> DomainResult<Self> {
        let mut ledger = Ledger::new();
        let codes = BillingAccountCodes::default();
        ledger.add_account(Account::new(&codes.cash, "Cash", crate::ledger::AccountKind::Asset, currency)?)?;
        ledger.add_account(Account::new(
            &codes.accounts_receivable,
            "Accounts Receivable",
            crate::ledger::AccountKind::Asset,
            currency,
        )?)?;
        ledger.add_account(Account::new(
            &codes.revenue,
            "Revenue",
            crate::ledger::AccountKind::Revenue,
            currency,
        )?)?;
        ledger.add_account(Account::new(
            &codes.tax_payable,
            "Tax Payable",
            crate::ledger::AccountKind::Liability,
            currency,
        )?)?;
        ledger.add_account(Account::new(
            &codes.customer_credit,
            "Customer Credit",
            crate::ledger::AccountKind::Liability,
            currency,
        )?)?;

        let policy = if currency == Currency::Eur {
            DunningPolicy::default_eur()
        } else {
            DunningPolicy::new(currency, vec![crate::dunning::DunningLevel::new(
                crate::dunning::ReminderLevel::Level1,
                7,
                Money::zero(currency),
                "Payment reminder",
            )?], false)?
        };

        Ok(Self {
            tax_engine: TaxEngine::new(),
            fx_rates: FxRateTable::new(),
            dunning_policy: policy,
            account_codes: codes,
            ledger,
            invoice_numbers: InvoiceNumberGenerator::new(),
            invoices: BTreeMap::new(),
            payments: BTreeMap::new(),
            credits: BTreeMap::new(),
            credit_notes: BTreeMap::new(),
            next_journal_seq: 1,
        })
    }

    /// Returns the tax engine for rule registration.
    pub fn tax_engine(&self) -> &TaxEngine {
        &self.tax_engine
    }

    /// Returns mutable tax engine.
    pub fn tax_engine_mut(&mut self) -> &mut TaxEngine {
        &mut self.tax_engine
    }

    /// Returns FX rate table.
    pub fn fx_rates(&self) -> &FxRateTable {
        &self.fx_rates
    }

    /// Returns mutable FX rate table.
    pub fn fx_rates_mut(&mut self) -> &mut FxRateTable {
        &mut self.fx_rates
    }

    /// Sets the dunning policy.
    pub fn set_dunning_policy(&mut self, policy: DunningPolicy) {
        self.dunning_policy = policy;
    }

    /// Returns the ledger.
    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Returns an invoice by id.
    pub fn invoice(&self, id: &str) -> Option<&Invoice> {
        self.invoices.get(id)
    }

    /// Returns a mutable invoice by id.
    pub fn invoice_mut(&mut self, id: &str) -> Option<&mut Invoice> {
        self.invoices.get_mut(id)
    }

    /// Lists all invoices.
    pub fn invoices(&self) -> Vec<&Invoice> {
        self.invoices.values().collect()
    }

    /// Returns a payment by id.
    pub fn payment(&self, id: &str) -> Option<&Payment> {
        self.payments.get(id)
    }

    /// Returns customer credit, if any.
    pub fn customer_credit(&self, customer_id: &str, currency: Currency) -> Option<&CustomerCredit> {
        self.credits.get(&credit_key(customer_id, currency))
    }

    /// Issues an invoice, assigns a yearly number, stores it, and posts AR/revenue/tax.
    pub fn issue_invoice(
        &mut self,
        invoice_id: impl Into<String>,
        request: IssueInvoiceRequest,
    ) -> DomainResult<Invoice> {
        let invoice_id = invoice_id.into();
        if self.invoices.contains_key(&invoice_id) {
            return Err(DomainError::Conflict(format!("invoice {invoice_id} already exists")));
        }
        let year = year_from_timestamp(request.issued_at);
        let number = self.invoice_numbers.next_for_year(year)?;
        let invoice = issue_invoice(InvoiceId::new(invoice_id.clone()), number, request, &self.tax_engine)?;

        self.post_issue_entry(&invoice)?;
        self.invoices.insert(invoice_id, invoice.clone());
        Ok(invoice)
    }

    fn post_issue_entry(&mut self, invoice: &Invoice) -> DomainResult<()> {
        let mut lines = Vec::new();
        lines.push(JournalLine::debit(&self.account_codes.accounts_receivable, invoice.gross_total)?);
        if invoice.net_total.minor > 0 {
            lines.push(JournalLine::credit(&self.account_codes.revenue, invoice.net_total)?);
        }
        if invoice.tax_total.minor > 0 {
            lines.push(JournalLine::credit(&self.account_codes.tax_payable, invoice.tax_total)?);
        }
        if lines.len() < 2 {
            // zero-tax zero-net shouldn't happen with validation, but keep ledger valid.
            lines.push(JournalLine::credit(&self.account_codes.revenue, Money::zero(invoice.currency))?);
            // remove the zero line and bail out as invalid instead
            return Err(DomainError::invalid("invoice", "invoice has no postable totals"));
        }
        let entry = JournalEntry::new(
            self.next_journal_id(),
            invoice.issued_at,
            format!("Invoice {}", invoice.number),
            Some(invoice.number.as_str()),
            lines,
        )?;
        self.ledger.post(entry)
    }

    /// Records a payment and allocates it to oldest open invoices for the customer.
    pub fn record_payment(&mut self, payment: Payment) -> DomainResult<PaymentAllocationResult> {
        if self.payments.contains_key(&payment.id) {
            return Err(DomainError::Conflict(format!("payment {} already exists", payment.id)));
        }
        let at = payment.received_at;
        let customer_id = payment.customer_id.as_str().to_owned();
        let currency = payment.amount.currency;
        let payment_id = payment.id.clone();
        let amount = payment.amount;

        self.payments.insert(payment.id.clone(), payment);
        // Post cash receipt. Unallocated portion goes to customer credit liability.
        self.post_payment_cash_entry(&payment_id, at, amount, &customer_id)?;

        let mut invoices: Vec<Invoice> = self.invoices.values().cloned().collect();
        let credit_key = credit_key(&customer_id, currency);
        let mut credit = self
            .credits
            .remove(&credit_key)
            .unwrap_or_else(|| CustomerCredit::new(depot_core::CustomerId::new(customer_id.clone()), currency));

        let payment_mut = self.payments.get_mut(&payment_id).expect("payment inserted");
        let result = allocate_payment(payment_mut, &mut invoices, Some(&mut credit), at)?;

        // write back mutated invoices
        for inv in invoices {
            self.invoices.insert(inv.id.as_str().to_owned(), inv);
        }
        self.credits.insert(credit_key, credit);

        if result.allocated_total.minor > 0 {
            self.post_payment_allocation_entry(&payment_id, at, result.allocated_total)?;
        }
        if result.credited_total.minor > 0 {
            self.post_customer_credit_entry(&payment_id, at, result.credited_total)?;
        }

        Ok(result)
    }

    fn post_payment_cash_entry(
        &mut self,
        payment_id: &str,
        at: Timestamp,
        amount: Money,
        _customer_id: &str,
    ) -> DomainResult<()> {
        // Cash increases, AR is reduced later on allocation; initially park in AR clearing
        // by debiting cash and crediting AR. If overpayment remains, allocation posts move
        // the excess to customer credit liability.
        let entry = JournalEntry::new(
            self.next_journal_id(),
            at,
            format!("Payment {payment_id} received"),
            Some(payment_id.to_owned()),
            vec![
                JournalLine::debit(&self.account_codes.cash, amount)?,
                JournalLine::credit(&self.account_codes.accounts_receivable, amount)?,
            ],
        )?;
        self.ledger.post(entry)
    }

    fn post_payment_allocation_entry(
        &mut self,
        payment_id: &str,
        at: Timestamp,
        _amount: Money,
    ) -> DomainResult<()> {
        // Allocation itself doesn't change cash/AR totals in this simplified model:
        // receipt already debited cash and credited AR. This hook exists so services
        // can extend posting behavior; we keep it as a no-op balanced marker by not posting.
        let _ = (payment_id, at);
        Ok(())
    }

    fn post_customer_credit_entry(
        &mut self,
        payment_id: &str,
        at: Timestamp,
        amount: Money,
    ) -> DomainResult<()> {
        // Reclassify overpayment: debit AR, credit customer credit liability.
        // The receipt entry credited AR for the full amount; the excess wasn't applied
        // to an invoice, so move it from AR reduction to customer credit.
        let entry = JournalEntry::new(
            self.next_journal_id(),
            at,
            format!("Overpayment {payment_id} to customer credit"),
            Some(payment_id.to_owned()),
            vec![
                JournalLine::debit(&self.account_codes.accounts_receivable, amount)?,
                JournalLine::credit(&self.account_codes.customer_credit, amount)?,
            ],
        )?;
        self.ledger.post(entry)
    }

    /// Voids an invoice and posts a reversing entry if needed.
    pub fn void_invoice(&mut self, invoice_id: &str, at: Timestamp, reason: impl Into<String>) -> DomainResult<()> {
        let reason = reason.into();
        let invoice = self
            .invoices
            .get_mut(invoice_id)
            .ok_or_else(|| DomainError::not_found("invoice", invoice_id.to_string()))?;
        let snapshot = invoice.clone();
        invoice.void(at, reason.clone())?;

        let mut lines = Vec::new();
        lines.push(JournalLine::credit(&self.account_codes.accounts_receivable, snapshot.gross_total)?);
        if snapshot.net_total.minor > 0 {
            lines.push(JournalLine::debit(&self.account_codes.revenue, snapshot.net_total)?);
        }
        if snapshot.tax_total.minor > 0 {
            lines.push(JournalLine::debit(&self.account_codes.tax_payable, snapshot.tax_total)?);
        }
        if lines.len() >= 2 {
            let entry = JournalEntry::new(
                self.next_journal_id(),
                at,
                format!("Void invoice {}", snapshot.number),
                Some(snapshot.number.as_str()),
                lines,
            )?;
            self.ledger.post(entry)?;
        }
        Ok(())
    }

    /// Issues a credit note for an invoice and records customer credit.
    pub fn issue_credit_note(
        &mut self,
        credit_note_id: impl Into<String>,
        invoice_id: &str,
        issued_at: Timestamp,
        reason: impl Into<String>,
        amount: Money,
    ) -> DomainResult<CreditNote> {
        let credit_note_id = credit_note_id.into();
        if self.credit_notes.contains_key(&credit_note_id) {
            return Err(DomainError::Conflict(format!("credit note {credit_note_id} already exists")));
        }
        let invoice = self
            .invoices
            .get_mut(invoice_id)
            .ok_or_else(|| DomainError::not_found("invoice", invoice_id.to_string()))?;
        let existing = self
            .credit_notes
            .values()
            .filter(|cn| cn.invoice_id.as_str() == invoice_id)
            .try_fold(Money::zero(invoice.currency), |acc, cn| acc.checked_add(cn.amount))?;
        let note = create_credit_note(invoice, credit_note_id.clone(), issued_at, reason, amount, existing)?;

        let credit_key = credit_key(invoice.customer_id.as_str(), amount.currency);
        let credit = self.credits.entry(credit_key).or_insert_with(|| {
            CustomerCredit::new(invoice.customer_id.clone(), amount.currency)
        });
        credit.add(issued_at, amount, format!("credit note {}", note.id))?;

        let entry = JournalEntry::new(
            self.next_journal_id(),
            issued_at,
            format!("Credit note {}", note.id),
            Some(note.id.clone()),
            vec![
                JournalLine::debit(&self.account_codes.revenue, amount)?,
                JournalLine::credit(&self.account_codes.customer_credit, amount)?,
            ],
        )?;
        self.ledger.post(entry)?;
        self.credit_notes.insert(credit_note_id, note.clone());
        Ok(note)
    }

    /// Runs dunning evaluation.
    pub fn evaluate_dunning(&self, at: Timestamp) -> DomainResult<Vec<DunningNotice>> {
        let invoices: Vec<Invoice> = self.invoices.values().cloned().collect();
        evaluate_dunning(&invoices, &self.dunning_policy, at)
    }

    /// Builds a revenue report.
    pub fn revenue_report(&self) -> DomainResult<RevenueReport> {
        let invoices: Vec<Invoice> = self.invoices.values().cloned().collect();
        RevenueReport::from_invoices(&invoices)
    }

    /// Exports invoices as CSV.
    pub fn export_invoices_csv(&self) -> DomainResult<String> {
        let invoices: Vec<Invoice> = self.invoices.values().cloned().collect();
        InvoiceCsvExporter::new().export(&invoices)
    }

    /// Exports invoice lines as CSV.
    pub fn export_invoice_lines_csv(&self) -> DomainResult<String> {
        let invoices: Vec<Invoice> = self.invoices.values().cloned().collect();
        InvoiceCsvExporter::new().export_lines(&invoices)
    }

    /// Returns trial balance rows.
    pub fn trial_balance(&self) -> DomainResult<Vec<TrialBalanceRow>> {
        self.ledger.trial_balance()
    }

    fn next_journal_id(&mut self) -> String {
        let id = format!("J-{:06}", self.next_journal_seq);
        self.next_journal_seq += 1;
        id
    }
}

fn credit_key(customer_id: &str, currency: Currency) -> String {
    format!("{}::{}", customer_id, currency.code())
}

fn year_from_timestamp(ts: Timestamp) -> i32 {
    let days = ts.day_index();
    civil_year_from_days(days)
}

/// Civil year from days since Unix epoch (proleptic Gregorian).
fn civil_year_from_days(days: i64) -> i32 {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    year as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::{InvoiceLineInput, TaxMode};
    use crate::tax::{RoundingMode, TaxClass, TaxRule};
    use depot_core::{CustomerId, LocationId};

    fn svc() -> BillingService {
        let mut svc = BillingService::new(Currency::Eur).unwrap();
        svc.tax_engine_mut()
            .register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "DE std").unwrap());
        svc
    }

    fn req() -> IssueInvoiceRequest {
        IssueInvoiceRequest {
            customer_id: CustomerId::new("C1"),
            seller_location_id: LocationId::new("L1"),
            seller_country: "DE".into(),
            buyer_country: Some("DE".into()),
            buyer_vat_id: None,
            currency: Currency::Eur,
            issued_at: Timestamp::from_millis(1_767_225_600_000), // 2026-01-01
            due_at: Timestamp::from_millis(1_767_225_600_000 + 30 * 86_400_000),
            tax_mode: TaxMode::Exclusive,
            rounding_mode: RoundingMode::PerLine,
            lines: vec![InvoiceLineInput::new("SKU-1", "Widget", 2, Money::eur(1000), TaxClass::Standard).unwrap()],
            reference: None,
            notes: None,
        }
    }

    #[test]
    fn issues_invoice_and_posts_ledger() {
        let mut svc = svc();
        let inv = svc.issue_invoice("INV-1", req()).unwrap();
        assert_eq!(inv.number.as_str(), "INV-2026-000001");
        assert_eq!(inv.gross_total, Money::eur(2380));
        let tb = svc.trial_balance().unwrap();
        let ar = tb.iter().find(|r| r.account_code == "1100").unwrap();
        assert_eq!(ar.debit_total, Money::eur(2380));
        assert!(svc.ledger().is_balanced().unwrap());
    }

    #[test]
    fn records_payment_allocates_and_credits_overpayment() {
        let mut svc = svc();
        let inv = svc.issue_invoice("INV-1", req()).unwrap();
        let p = Payment::new(
            "P1",
            CustomerId::new("C1"),
            Money::eur(3000),
            Timestamp::from_millis(inv.issued_at.0 + 86_400_000),
            None,
            None,
        )
        .unwrap();
        let res = svc.record_payment(p).unwrap();
        assert_eq!(res.allocated_total, Money::eur(2380));
        assert_eq!(res.credited_total, Money::eur(620));
        let inv = svc.invoice("INV-1").unwrap();
        assert_eq!(inv.status, crate::invoice::InvoiceStatus::Paid);
        let credit = svc.customer_credit("C1", Currency::Eur).unwrap();
        assert_eq!(credit.balance, Money::eur(620));
        assert!(svc.ledger().is_balanced().unwrap());
    }
}
