//! Invoice model.
//!
//! Provides invoice line items, yearly invoice numbering (`INV-YYYY-NNNNNN`),
//! invoice issue/void lifecycle, and credit-note creation.

use crate::tax::{PriceMode, RoundingMode, TaxClass, TaxComputation, TaxEngine};
use depot_core::{
    Currency, CustomerId, DomainError, DomainResult, InvoiceId, LocationId, Money, Timestamp,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Invoice lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InvoiceStatus {
    /// Draft invoice, not yet issued.
    Draft,
    /// Issued and awaiting payment.
    Issued,
    /// Fully paid.
    Paid,
    /// Partially paid; remaining balance still open.
    PartiallyPaid,
    /// Voided after issue; no balance may be collected.
    Voided,
}

impl InvoiceStatus {
    /// Returns true when the invoice is open for payment allocation.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Issued | Self::PartiallyPaid)
    }

    /// Stable label for reports/exports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Issued => "issued",
            Self::Paid => "paid",
            Self::PartiallyPaid => "partially_paid",
            Self::Voided => "voided",
        }
    }
}

/// Invoice numbering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaxMode {
    /// Tax is added on top of net prices.
    Exclusive,
    /// Prices include tax.
    Inclusive,
}

impl From<TaxMode> for PriceMode {
    fn from(value: TaxMode) -> Self {
        match value {
            TaxMode::Exclusive => PriceMode::Exclusive,
            TaxMode::Inclusive => PriceMode::Inclusive,
        }
    }
}

/// Input used to create an invoice line before tax computation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceLineInput {
    /// SKU or free-form item code.
    pub sku: String,
    /// Human-readable description.
    pub description: String,
    /// Quantity, must be positive.
    pub quantity: i64,
    /// Unit amount in the selected price mode.
    pub unit_price: Money,
    /// Product tax class.
    pub tax_class: TaxClass,
}

impl InvoiceLineInput {
    /// Validates and creates a line input.
    pub fn new(
        sku: impl Into<String>,
        description: impl Into<String>,
        quantity: i64,
        unit_price: Money,
        tax_class: TaxClass,
    ) -> DomainResult<Self> {
        let sku = sku.into();
        let description = description.into();
        if sku.trim().is_empty() {
            return Err(DomainError::invalid("sku", "sku must not be empty"));
        }
        if description.trim().is_empty() {
            return Err(DomainError::invalid(
                "description",
                "description must not be empty",
            ));
        }
        if quantity <= 0 {
            return Err(DomainError::invalid(
                "quantity",
                format!("quantity must be > 0, got {quantity}"),
            ));
        }
        if unit_price.minor < 0 {
            return Err(DomainError::invalid(
                "unit_price",
                "unit price must be non-negative",
            ));
        }
        Ok(Self {
            sku,
            description,
            quantity,
            unit_price,
            tax_class,
        })
    }

    /// Line amount in price mode (quantity * unit price).
    pub fn line_amount(&self) -> Money {
        self.unit_price.times(self.quantity)
    }
}

/// A fully computed invoice line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceLine {
    /// 1-based line number.
    pub line_no: usize,
    /// SKU/item code.
    pub sku: String,
    /// Description.
    pub description: String,
    /// Quantity.
    pub quantity: i64,
    /// Unit amount in the invoice price mode.
    pub unit_price: Money,
    /// Tax class.
    pub tax_class: TaxClass,
    /// Line amount before tax in exclusive mode, or gross in inclusive mode.
    pub entered_amount: Money,
    /// Computed net amount.
    pub net: Money,
    /// Computed tax amount.
    pub tax: Money,
    /// Computed gross amount.
    pub gross: Money,
    /// Applied tax rate in basis points.
    pub rate_bps: i64,
    /// True when reverse charge was applied.
    pub reverse_charge: bool,
}

/// Parsed/structured invoice number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InvoiceNumber {
    year: i32,
    seq: u32,
}

impl InvoiceNumber {
    /// Creates a validated invoice number.
    pub fn new(year: i32, seq: u32) -> DomainResult<Self> {
        if !(1970..=9999).contains(&year) {
            return Err(DomainError::invalid(
                "year",
                format!("year must be 1970..=9999, got {year}"),
            ));
        }
        if seq == 0 || seq > 999_999 {
            return Err(DomainError::invalid(
                "seq",
                format!("sequence must be 1..=999999, got {seq}"),
            ));
        }
        Ok(Self { year, seq })
    }

    /// Year component.
    pub fn year(&self) -> i32 {
        self.year
    }

    /// Sequence component.
    pub fn seq(&self) -> u32 {
        self.seq
    }

    /// Formats as `INV-YYYY-NNNNNN`.
    pub fn as_str(&self) -> String {
        let mut out = String::with_capacity(15);
        // format! is fine; keep deterministic.
        let _ = write!(out, "INV-{:04}-{:06}", self.year, self.seq);
        out
    }

    /// Parses an invoice number string.
    pub fn parse(raw: &str) -> DomainResult<Self> {
        let raw = raw.trim();
        let parts: Vec<&str> = raw.split('-').collect();
        if parts.len() != 3 || parts[0] != "INV" {
            return Err(DomainError::invalid(
                "invoice_number",
                format!("expected INV-YYYY-NNNNNN, got {raw:?}"),
            ));
        }
        let year: i32 = parts[1]
            .parse()
            .map_err(|_| DomainError::invalid("invoice_number", "invalid year"))?;
        let seq: u32 = parts[2]
            .parse()
            .map_err(|_| DomainError::invalid("invoice_number", "invalid sequence"))?;
        Self::new(year, seq)
    }
}

impl std::fmt::Display for InvoiceNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.as_str())
    }
}

/// Deterministic yearly invoice numbering generator.
///
/// Sequence resets when the requested year changes.
#[derive(Debug, Clone)]
pub struct InvoiceNumberGenerator {
    current_year: Option<i32>,
    next_seq: u32,
}

impl InvoiceNumberGenerator {
    /// Creates a new generator with no year assigned.
    pub fn new() -> Self {
        Self {
            current_year: None,
            next_seq: 1,
        }
    }

    /// Creates a generator starting at a specific next sequence for a year.
    pub fn with_next(year: i32, next_seq: u32) -> DomainResult<Self> {
        InvoiceNumber::new(year, next_seq)?;
        Ok(Self {
            current_year: Some(year),
            next_seq,
        })
    }

    /// Issues the next number for `year`.
    pub fn next_for_year(&mut self, year: i32) -> DomainResult<InvoiceNumber> {
        if !(1970..=9999).contains(&year) {
            return Err(DomainError::invalid(
                "year",
                format!("year must be 1970..=9999, got {year}"),
            ));
        }
        match self.current_year {
            Some(current) if current == year => {}
            _ => {
                self.current_year = Some(year);
                self.next_seq = 1;
            }
        }
        let seq = self.next_seq;
        if seq > 999_999 {
            return Err(DomainError::Conflict(format!(
                "invoice sequence exhausted for year {year}"
            )));
        }
        self.next_seq += 1;
        InvoiceNumber::new(year, seq)
    }

    /// Peeks the next sequence for a year without consuming it.
    pub fn peek_next_seq(&self, year: i32) -> u32 {
        match self.current_year {
            Some(current) if current == year => self.next_seq,
            _ => 1,
        }
    }
}

impl Default for InvoiceNumberGenerator {
    fn default() -> Self {
        Self::new()
    }
}

/// Invoice aggregate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invoice {
    /// Stable invoice id.
    pub id: InvoiceId,
    /// Human-readable yearly number.
    pub number: InvoiceNumber,
    /// Customer receiving the invoice.
    pub customer_id: CustomerId,
    /// Seller warehouse/location for reporting context.
    pub seller_location_id: LocationId,
    /// Seller country (ISO alpha-2).
    pub seller_country: String,
    /// Buyer country (ISO alpha-2), if known.
    pub buyer_country: Option<String>,
    /// Buyer VAT id, required for B2B EU reverse charge.
    pub buyer_vat_id: Option<String>,
    /// Invoice currency.
    pub currency: Currency,
    /// Issue timestamp.
    pub issued_at: Timestamp,
    /// Payment due timestamp.
    pub due_at: Timestamp,
    /// Current status.
    pub status: InvoiceStatus,
    /// Price mode.
    pub tax_mode: TaxMode,
    /// Rounding mode.
    pub rounding_mode: RoundingMode,
    /// Computed line items.
    pub lines: Vec<InvoiceLine>,
    /// Net total.
    pub net_total: Money,
    /// Tax total.
    pub tax_total: Money,
    /// Gross total.
    pub gross_total: Money,
    /// Amount paid so far.
    pub amount_paid: Money,
    /// Remaining due amount.
    pub amount_due: Money,
    /// Optional external reference / PO number.
    pub reference: Option<String>,
    /// Free-form notes.
    pub notes: Option<String>,
    /// Void timestamp, if voided.
    pub voided_at: Option<Timestamp>,
    /// Void reason, if voided.
    pub void_reason: Option<String>,
    /// Linked credit note ids.
    pub credit_note_ids: Vec<String>,
}

impl Invoice {
    /// Returns true when the invoice can accept payments.
    pub fn is_open_for_payment(&self) -> bool {
        self.status.is_open() && self.amount_due.minor > 0
    }

    /// Returns true when the invoice is overdue at `at`.
    pub fn is_overdue(&self, at: Timestamp) -> bool {
        self.is_open_for_payment() && at.0 > self.due_at.0
    }

    /// Days overdue at `at`; zero if not overdue.
    pub fn days_overdue(&self, at: Timestamp) -> i64 {
        if !self.is_overdue(at) {
            return 0;
        }
        let diff = at.0 - self.due_at.0;
        diff.div_euclid(86_400_000)
    }

    /// Applies a payment amount to the invoice.
    pub fn apply_payment(&mut self, amount: Money) -> DomainResult<()> {
        if !self.is_open_for_payment() {
            return Err(DomainError::Conflict(format!(
                "invoice {} is not open for payment",
                self.number
            )));
        }
        if amount.currency != self.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: amount.currency.code().into(),
            });
        }
        if amount.minor <= 0 {
            return Err(DomainError::invalid(
                "amount",
                "payment amount must be positive",
            ));
        }
        if amount.minor > self.amount_due.minor {
            return Err(DomainError::invalid(
                "amount",
                format!(
                    "payment {} exceeds amount due {}",
                    amount, self.amount_due
                ),
            ));
        }
        self.amount_paid = self.amount_paid.checked_add(amount)?;
        self.amount_due = self.gross_total.checked_sub(self.amount_paid)?;
        self.status = if self.amount_due.minor == 0 {
            InvoiceStatus::Paid
        } else {
            InvoiceStatus::PartiallyPaid
        };
        Ok(())
    }

    /// Voids an issued/partially paid invoice with no allocated payments.
    pub fn void(&mut self, at: Timestamp, reason: impl Into<String>) -> DomainResult<()> {
        if !matches!(self.status, InvoiceStatus::Issued | InvoiceStatus::PartiallyPaid) {
            return Err(DomainError::InvalidTransition {
                from: self.status.as_str().into(),
                to: "voided".into(),
            });
        }
        if self.amount_paid.minor != 0 {
            return Err(DomainError::Conflict(
                "cannot void invoice with allocated payments; issue a credit note instead".into(),
            ));
        }
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(DomainError::invalid("reason", "void reason must not be empty"));
        }
        self.status = InvoiceStatus::Voided;
        self.voided_at = Some(at);
        self.void_reason = Some(reason);
        self.amount_due = Money::zero(self.currency);
        Ok(())
    }
}

/// Credit note issued against an invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditNote {
    /// Credit note identifier.
    pub id: String,
    /// Source invoice id.
    pub invoice_id: InvoiceId,
    /// Source invoice number.
    pub invoice_number: InvoiceNumber,
    /// Issue timestamp.
    pub issued_at: Timestamp,
    /// Reason for credit.
    pub reason: String,
    /// Credited amount (positive).
    pub amount: Money,
    /// Whether the credit note has been applied to customer credit.
    pub applied_to_credit: bool,
}

impl CreditNote {
    /// Creates a validated credit note.
    pub fn new(
        id: impl Into<String>,
        invoice_id: InvoiceId,
        invoice_number: InvoiceNumber,
        issued_at: Timestamp,
        reason: impl Into<String>,
        amount: Money,
    ) -> DomainResult<Self> {
        let id = id.into();
        let reason = reason.into();
        if id.trim().is_empty() {
            return Err(DomainError::invalid("id", "credit note id must not be empty"));
        }
        if reason.trim().is_empty() {
            return Err(DomainError::invalid(
                "reason",
                "credit note reason must not be empty",
            ));
        }
        if amount.minor <= 0 {
            return Err(DomainError::invalid(
                "amount",
                "credit note amount must be positive",
            ));
        }
        Ok(Self {
            id,
            invoice_id,
            invoice_number,
            issued_at,
            reason,
            amount,
            applied_to_credit: false,
        })
    }
}

/// Builder-style input for issuing an invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueInvoiceRequest {
    pub customer_id: CustomerId,
    pub seller_location_id: LocationId,
    pub seller_country: String,
    pub buyer_country: Option<String>,
    pub buyer_vat_id: Option<String>,
    pub currency: Currency,
    pub issued_at: Timestamp,
    pub due_at: Timestamp,
    pub tax_mode: TaxMode,
    pub rounding_mode: RoundingMode,
    pub lines: Vec<InvoiceLineInput>,
    pub reference: Option<String>,
    pub notes: Option<String>,
}

impl IssueInvoiceRequest {
    /// Basic validation independent of tax rules.
    pub fn validate(&self) -> DomainResult<()> {
        if self.lines.is_empty() {
            return Err(DomainError::invalid("lines", "invoice must have at least one line"));
        }
        if self.due_at.0 < self.issued_at.0 {
            return Err(DomainError::invalid(
                "due_at",
                "due date cannot be before issue date",
            ));
        }
        for line in &self.lines {
            if line.unit_price.currency != self.currency {
                return Err(DomainError::CurrencyMismatch {
                    left: self.currency.code().into(),
                    right: line.unit_price.currency.code().into(),
                });
            }
        }
        if let Some(reference) = &self.reference {
            if reference.trim().is_empty() {
                return Err(DomainError::invalid(
                    "reference",
                    "reference must not be blank when present",
                ));
            }
        }
        Ok(())
    }
}

/// Computes invoice lines and totals from a request.
pub fn compute_invoice(
    request: &IssueInvoiceRequest,
    tax_engine: &TaxEngine,
) -> DomainResult<(Vec<InvoiceLine>, TaxComputation)> {
    request.validate()?;
    let amounts: Vec<(Money, TaxClass)> = request
        .lines
        .iter()
        .map(|l| (l.line_amount(), l.tax_class))
        .collect();
    let computation = tax_engine.compute_invoice(
        &request.seller_country,
        &amounts,
        request.tax_mode.into(),
        request.rounding_mode,
        request.buyer_country.as_deref(),
        request.buyer_vat_id.as_deref(),
    )?;

    let mut lines = Vec::with_capacity(request.lines.len());
    for (idx, input) in request.lines.iter().enumerate() {
        let tax_line = &computation.lines[idx];
        lines.push(InvoiceLine {
            line_no: idx + 1,
            sku: input.sku.clone(),
            description: input.description.clone(),
            quantity: input.quantity,
            unit_price: input.unit_price,
            tax_class: input.tax_class,
            entered_amount: input.line_amount(),
            net: tax_line.net,
            tax: tax_line.tax,
            gross: tax_line.gross,
            rate_bps: tax_line.rate_bps,
            reverse_charge: tax_line.reverse_charge,
        });
    }
    Ok((lines, computation))
}

/// Creates an issued invoice.
pub fn issue_invoice(
    id: InvoiceId,
    number: InvoiceNumber,
    request: IssueInvoiceRequest,
    tax_engine: &TaxEngine,
) -> DomainResult<Invoice> {
    let (lines, computation) = compute_invoice(&request, tax_engine)?;
    let amount_due = computation.gross_total;
    Ok(Invoice {
        id,
        number,
        customer_id: request.customer_id,
        seller_location_id: request.seller_location_id,
        seller_country: crate::tax::normalize_country(&request.seller_country)?,
        buyer_country: match request.buyer_country {
            Some(c) => Some(crate::tax::normalize_country(&c)?),
            None => None,
        },
        buyer_vat_id: match request.buyer_vat_id {
            Some(v) if !v.trim().is_empty() => Some(crate::tax::validate_vat_id(&v)?),
            _ => None,
        },
        currency: request.currency,
        issued_at: request.issued_at,
        due_at: request.due_at,
        status: InvoiceStatus::Issued,
        tax_mode: request.tax_mode,
        rounding_mode: request.rounding_mode,
        lines,
        net_total: computation.net_total,
        tax_total: computation.tax_total,
        gross_total: computation.gross_total,
        amount_paid: Money::zero(request.currency),
        amount_due,
        reference: request.reference,
        notes: request.notes,
        voided_at: None,
        void_reason: None,
        credit_note_ids: Vec::new(),
    })
}

/// Creates a credit note for an invoice.
///
/// Credit notes are limited to the invoice gross total minus previously issued
/// credit notes tracked on the invoice.
pub fn create_credit_note(
    invoice: &mut Invoice,
    credit_note_id: impl Into<String>,
    issued_at: Timestamp,
    reason: impl Into<String>,
    amount: Money,
    existing_credit_total: Money,
) -> DomainResult<CreditNote> {
    if amount.currency != invoice.currency {
        return Err(DomainError::CurrencyMismatch {
            left: invoice.currency.code().into(),
            right: amount.currency.code().into(),
        });
    }
    if existing_credit_total.currency != invoice.currency {
        return Err(DomainError::CurrencyMismatch {
            left: invoice.currency.code().into(),
            right: existing_credit_total.currency.code().into(),
        });
    }
    let max_credit = invoice.gross_total.checked_sub(existing_credit_total)?;
    if amount.minor > max_credit.minor {
        return Err(DomainError::invalid(
            "amount",
            format!("credit amount {} exceeds remaining creditable {}", amount, max_credit),
        ));
    }
    let note = CreditNote::new(
        credit_note_id,
        invoice.id.clone(),
        invoice.number.clone(),
        issued_at,
        reason,
        amount,
    )?;
    invoice.credit_note_ids.push(note.id.clone());
    Ok(note)
}

/// Helper index for invoices by customer.
#[derive(Debug, Default, Clone)]
pub struct InvoiceIndex {
    by_customer: BTreeMap<String, Vec<InvoiceId>>,
}

impl InvoiceIndex {
    /// Creates an empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Indexes an invoice.
    pub fn insert(&mut self, customer_id: &CustomerId, invoice_id: InvoiceId) {
        self.by_customer
            .entry(customer_id.as_str().to_owned())
            .or_default()
            .push(invoice_id);
    }

    /// Returns invoice ids for a customer.
    pub fn ids_for_customer(&self, customer_id: &CustomerId) -> &[InvoiceId] {
        self.by_customer
            .get(customer_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tax::{RoundingMode, TaxRule};
    use depot_core::{Currency, Timestamp};

    fn engine() -> TaxEngine {
        let mut e = TaxEngine::new();
        e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "DE std").unwrap());
        e
    }

    fn req() -> IssueInvoiceRequest {
        IssueInvoiceRequest {
            customer_id: CustomerId::new("CUST-1"),
            seller_location_id: LocationId::new("LOC-1"),
            seller_country: "DE".into(),
            buyer_country: Some("DE".into()),
            buyer_vat_id: None,
            currency: Currency::Eur,
            issued_at: Timestamp::from_millis(1_700_000_000_000),
            due_at: Timestamp::from_millis(1_700_000_000_000 + 30 * 86_400_000),
            tax_mode: TaxMode::Exclusive,
            rounding_mode: RoundingMode::PerLine,
            lines: vec![InvoiceLineInput::new(
                "SKU-1",
                "Widget",
                2,
                Money::eur(1000),
                TaxClass::Standard,
            )
            .unwrap()],
            reference: None,
            notes: None,
        }
    }

    #[test]
    fn number_format_and_parse() {
        let n = InvoiceNumber::new(2026, 123).unwrap();
        assert_eq!(n.as_str(), "INV-2026-000123");
        assert_eq!(InvoiceNumber::parse("INV-2026-000123").unwrap(), n);
    }

    #[test]
    fn generator_resets_by_year() {
        let mut g = InvoiceNumberGenerator::new();
        assert_eq!(g.next_for_year(2026).unwrap().as_str(), "INV-2026-000001");
        assert_eq!(g.next_for_year(2026).unwrap().as_str(), "INV-2026-000002");
        assert_eq!(g.next_for_year(2027).unwrap().as_str(), "INV-2027-000001");
    }

    #[test]
    fn issue_and_void() {
        let mut g = InvoiceNumberGenerator::new();
        let num = g.next_for_year(2026).unwrap();
        let mut inv = issue_invoice(InvoiceId::new("INV-1"), num, req(), &engine()).unwrap();
        assert_eq!(inv.status, InvoiceStatus::Issued);
        assert_eq!(inv.gross_total, Money::eur(2380));
        inv.void(Timestamp::from_millis(1_700_000_100_000), "mistake")
            .unwrap();
        assert_eq!(inv.status, InvoiceStatus::Voided);
    }
}
