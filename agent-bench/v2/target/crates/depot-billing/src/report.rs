//! Revenue reports and CSV export.
//!
//! Reports aggregate issued (non-voided) invoices by period/month and by
//! currency. CSV export emits a deterministic RFC4180-style representation.

use crate::invoice::{Invoice, InvoiceStatus};
use depot_core::{Currency, DomainError, DomainResult, Money, Timestamp};
use std::collections::BTreeMap;

/// Month bucket key in UTC-like calendar arithmetic based on epoch millis.
///
/// This uses a simple proleptic Gregorian approximation from day index; it is
/// deterministic and sufficient for reporting in a system that stores timestamps
/// as epoch milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MonthBucket {
    /// Year, e.g. 2026.
    pub year: i32,
    /// Month 1-12.
    pub month: u32,
}

impl MonthBucket {
    /// Creates a validated month bucket.
    pub fn new(year: i32, month: u32) -> DomainResult<Self> {
        if !(1970..=9999).contains(&year) {
            return Err(DomainError::invalid("year", "year out of range"));
        }
        if !(1..=12).contains(&month) {
            return Err(DomainError::invalid("month", "month must be 1..=12"));
        }
        Ok(Self { year, month })
    }

    /// Returns the bucket containing `ts`.
    pub fn from_timestamp(ts: Timestamp) -> Self {
        let (year, month, _day) = civil_from_days(ts.day_index());
        Self { year, month }
    }

    /// Label like `2026-04`.
    pub fn label(&self) -> String {
        format!("{:04}-{:02}", self.year, self.month)
    }
}

/// Revenue aggregate bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevenueBucket {
    /// Bucket label (`2026-04`, `total`, or currency code).
    pub label: String,
    /// Currency for monetary fields.
    pub currency: Currency,
    /// Number of invoices included.
    pub invoice_count: usize,
    /// Net total.
    pub net_total: Money,
    /// Tax total.
    pub tax_total: Money,
    /// Gross total.
    pub gross_total: Money,
    /// Paid amount.
    pub paid_total: Money,
    /// Outstanding amount due.
    pub due_total: Money,
}

impl RevenueBucket {
    fn new(label: String, currency: Currency) -> Self {
        Self {
            label,
            currency,
            invoice_count: 0,
            net_total: Money::zero(currency),
            tax_total: Money::zero(currency),
            gross_total: Money::zero(currency),
            paid_total: Money::zero(currency),
            due_total: Money::zero(currency),
        }
    }

    fn add_invoice(&mut self, invoice: &Invoice) -> DomainResult<()> {
        self.ensure_currency(invoice.currency)?;
        self.invoice_count += 1;
        self.net_total = self.net_total.checked_add(invoice.net_total)?;
        self.tax_total = self.tax_total.checked_add(invoice.tax_total)?;
        self.gross_total = self.gross_total.checked_add(invoice.gross_total)?;
        self.paid_total = self.paid_total.checked_add(invoice.amount_paid)?;
        self.due_total = self.due_total.checked_add(invoice.amount_due)?;
        Ok(())
    }

    fn ensure_currency(&self, currency: Currency) -> DomainResult<()> {
        if self.currency != currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: currency.code().into(),
            });
        }
        Ok(())
    }
}

/// Revenue report for a set of invoices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RevenueReport {
    /// Buckets by month label and currency.
    pub by_month: Vec<RevenueBucket>,
    /// Buckets by currency.
    pub by_currency: Vec<RevenueBucket>,
    /// Totals by currency.
    pub totals: Vec<RevenueBucket>,
}

impl RevenueReport {
    /// Builds a report from invoices.
    ///
    /// Voided invoices are excluded from revenue totals. Draft invoices are
    /// excluded unless they are issued/paid/partially paid/voided states are
    /// considered; only issued/partially paid/paid are included.
    pub fn from_invoices(invoices: &[Invoice]) -> DomainResult<Self> {
        let mut month_map: BTreeMap<(String, Currency), RevenueBucket> = BTreeMap::new();
        let mut currency_map: BTreeMap<Currency, RevenueBucket> = BTreeMap::new();

        for inv in invoices {
            if !is_revenue_invoice(inv.status) {
                continue;
            }
            let month = MonthBucket::from_timestamp(inv.issued_at).label();
            let month_key = (month.clone(), inv.currency);
            let month_bucket = month_map
                .entry(month_key)
                .or_insert_with(|| RevenueBucket::new(month, inv.currency));
            month_bucket.add_invoice(inv)?;

            let currency_bucket = currency_map
                .entry(inv.currency)
                .or_insert_with(|| RevenueBucket::new(inv.currency.code().to_owned(), inv.currency));
            currency_bucket.add_invoice(inv)?;
        }

        let by_month = month_map.into_values().collect();
        let by_currency: Vec<RevenueBucket> = currency_map.values().cloned().collect();
        let totals = by_currency.clone();
        Ok(Self {
            by_month,
            by_currency,
            totals,
        })
    }

    /// Returns the total for a currency, if present.
    pub fn total_for_currency(&self, currency: Currency) -> Option<&RevenueBucket> {
        self.totals.iter().find(|b| b.currency == currency)
    }
}

fn is_revenue_invoice(status: InvoiceStatus) -> bool {
    matches!(
        status,
        InvoiceStatus::Issued | InvoiceStatus::PartiallyPaid | InvoiceStatus::Paid
    )
}

/// CSV exporter for invoices.
#[derive(Debug, Default, Clone)]
pub struct InvoiceCsvExporter;

impl InvoiceCsvExporter {
    /// Creates a new exporter.
    pub fn new() -> Self {
        Self
    }

    /// Exports invoices as CSV with a header row.
    ///
    /// Columns are deterministic and suitable for downstream imports.
    pub fn export(&self, invoices: &[Invoice]) -> DomainResult<String> {
        let mut out = String::new();
        out.push_str(
            "invoice_id,invoice_number,customer_id,status,currency,issued_at_ms,due_at_ms,net_minor,tax_minor,gross_minor,paid_minor,due_minor,reference\n",
        );
        let mut rows: Vec<&Invoice> = invoices.iter().collect();
        rows.sort_by(|a, b| a.number.cmp(&b.number).then_with(|| a.id.as_str().cmp(b.id.as_str())));
        for inv in rows {
            let reference = inv.reference.as_deref().unwrap_or("");
            let row = [
                inv.id.as_str().to_owned(),
                inv.number.as_str(),
                inv.customer_id.as_str().to_owned(),
                inv.status.as_str().to_owned(),
                inv.currency.code().to_owned(),
                inv.issued_at.0.to_string(),
                inv.due_at.0.to_string(),
                inv.net_total.minor.to_string(),
                inv.tax_total.minor.to_string(),
                inv.gross_total.minor.to_string(),
                inv.amount_paid.minor.to_string(),
                inv.amount_due.minor.to_string(),
                reference.to_owned(),
            ];
            write_csv_row(&mut out, &row);
        }
        Ok(out)
    }

    /// Exports invoice line items as CSV.
    pub fn export_lines(&self, invoices: &[Invoice]) -> DomainResult<String> {
        let mut out = String::new();
        out.push_str(
            "invoice_number,line_no,sku,description,quantity,unit_minor,tax_class,net_minor,tax_minor,gross_minor,rate_bps,reverse_charge\n",
        );
        let mut rows: Vec<&Invoice> = invoices.iter().collect();
        rows.sort_by(|a, b| a.number.cmp(&b.number).then_with(|| a.id.as_str().cmp(b.id.as_str())));
        for inv in rows {
            for line in &inv.lines {
                let row = [
                    inv.number.as_str(),
                    line.line_no.to_string(),
                    line.sku.clone(),
                    line.description.clone(),
                    line.quantity.to_string(),
                    line.unit_price.minor.to_string(),
                    line.tax_class.as_str().to_owned(),
                    line.net.minor.to_string(),
                    line.tax.minor.to_string(),
                    line.gross.minor.to_string(),
                    line.rate_bps.to_string(),
                    if line.reverse_charge { "true" } else { "false" }.to_owned(),
                ];
                write_csv_row(&mut out, &row);
            }
        }
        Ok(out)
    }
}

fn write_csv_row(out: &mut String, fields: &[String]) {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_csv_field(out, field);
    }
    out.push('\n');
}

fn push_csv_field(out: &mut String, field: &str) {
    let needs_quotes = field.contains(',')
        || field.contains('"');
    if !needs_quotes {
        out.push_str(field);
        return;
    }
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push('"');
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out.push('"');
}

/// Converts days since Unix epoch to civil date (proleptic Gregorian).
///
/// Algorithm from Howard Hinnant's civil_from_days.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::{
        issue_invoice, InvoiceLineInput, InvoiceNumberGenerator, IssueInvoiceRequest, TaxMode,
    };
    use crate::tax::{RoundingMode, TaxClass, TaxEngine, TaxRule};
    use depot_core::{CustomerId, InvoiceId, LocationId};

    fn engine() -> TaxEngine {
        let mut e = TaxEngine::new();
        e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "std").unwrap());
        e
    }

    fn inv(id: &str, ts: i64) -> Invoice {
        let mut g = InvoiceNumberGenerator::new();
        let req = IssueInvoiceRequest {
            customer_id: CustomerId::new("C1"),
            seller_location_id: LocationId::new("L1"),
            seller_country: "DE".into(),
            buyer_country: Some("DE".into()),
            buyer_vat_id: None,
            currency: Currency::Eur,
            issued_at: Timestamp::from_millis(ts),
            due_at: Timestamp::from_millis(ts + 86_400_000),
            tax_mode: TaxMode::Exclusive,
            rounding_mode: RoundingMode::PerLine,
            lines: vec![InvoiceLineInput::new("SKU", "d", 1, Money::eur(1000), TaxClass::Standard).unwrap()],
            reference: Some("PO,1".into()),
            notes: None,
        };
        issue_invoice(InvoiceId::new(id), g.next_for_year(2026).unwrap(), req, &engine()).unwrap()
    }

    #[test]
    fn month_bucket_from_timestamp() {
        // 2026-01-01T00:00:00Z
        let ts = Timestamp::from_millis(1_767_225_600_000);
        let b = MonthBucket::from_timestamp(ts);
        assert_eq!(b.year, 2026);
        assert_eq!(b.month, 1);
    }

    #[test]
    fn csv_quotes_fields() {
        let inv = inv("I1", 1_767_225_600_000);
        let csv = InvoiceCsvExporter::new().export(&[inv]).unwrap();
        assert!(csv.contains("\"PO,1\""));
        assert!(csv.starts_with("invoice_id,invoice_number"));
    }
}
