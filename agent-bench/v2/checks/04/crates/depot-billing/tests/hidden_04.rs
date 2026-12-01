use depot_billing::invoice::{
    issue_invoice, InvoiceLineInput, InvoiceNumberGenerator, IssueInvoiceRequest, TaxMode,
};
use depot_billing::report::InvoiceCsvExporter;
use depot_billing::tax::{RoundingMode, TaxClass, TaxEngine, TaxRule};
use depot_core::{Currency, CustomerId, InvoiceId, LocationId, Money, Timestamp};

fn engine() -> TaxEngine {
    let mut e = TaxEngine::new();
    e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "std").unwrap());
    e
}

fn make_invoice(reference: Option<&str>, description: &str) -> depot_billing::invoice::Invoice {
    let mut g = InvoiceNumberGenerator::new();
    let req = IssueInvoiceRequest {
        customer_id: CustomerId::new("CUST-1"),
        seller_location_id: LocationId::new("LOC-DE-1"),
        seller_country: "DE".into(),
        buyer_country: Some("DE".into()),
        buyer_vat_id: None,
        currency: Currency::Eur,
        issued_at: Timestamp::from_millis(1_767_225_600_000),
        due_at: Timestamp::from_millis(1_767_225_600_000 + 86_400_000),
        tax_mode: TaxMode::Exclusive,
        rounding_mode: RoundingMode::PerLine,
        lines: vec![InvoiceLineInput::new(
            "SKU-1",
            description,
            1,
            Money::eur(1000),
            TaxClass::Standard,
        )
        .unwrap()],
        reference: reference.map(str::to_owned),
        notes: None,
    };
    issue_invoice(
        InvoiceId::new("INV-1"),
        g.next_for_year(2026).unwrap(),
        req,
        &engine(),
    )
    .unwrap()
}

fn parse_csv(csv: &str) -> Vec<Vec<String>> {
    // RFC4180-aware parser: handles quoted fields with commas, quotes, newlines.
    let mut rows = Vec::new();
    let mut chars = csv.chars().peekable();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == ',' {
            row.push(std::mem::take(&mut field));
        } else if ch == '\n' {
            row.push(std::mem::take(&mut field));
            if !(row.len() == 1 && row[0].is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else if ch == '\r' {
            // ignore, handle \n
        } else {
            field.push(ch);
        }
    }
    if in_quotes || !field.is_empty() || !row.is_empty() {
        row.push(field);
        if !(row.len() == 1 && row[0].is_empty()) {
            rows.push(row);
        }
    }
    rows
}

#[test]
fn export_quotes_newline_in_reference() {
    let inv = make_invoice(Some("PO\n42"), "Widget");
    let csv = InvoiceCsvExporter::new().export(&[inv]).unwrap();
    let rows = parse_csv(&csv);
    assert_eq!(rows.len(), 2, "csv: {csv:?}");
    assert_eq!(rows[1][12], "PO\n42");
    // raw format: field must be quoted
    assert!(
        csv.contains("\"PO\n42\""),
        "newline in reference must be quoted in raw CSV: {csv:?}"
    );
}

#[test]
fn export_quotes_newline_in_line_description() {
    let inv = make_invoice(Some("PO-1"), "Widget\nLarge");
    let csv = InvoiceCsvExporter::new().export_lines(&[inv]).unwrap();
    let rows = parse_csv(&csv);
    assert_eq!(rows.len(), 2, "csv: {csv:?}");
    assert_eq!(rows[1][3], "Widget\nLarge");
    assert!(
        csv.contains("\"Widget\nLarge\""),
        "newline in description must be quoted in raw CSV: {csv:?}"
    );
}

#[test]
fn export_quotes_carriage_return_in_reference() {
    let inv = make_invoice(Some("PO\r42"), "Widget");
    let csv = InvoiceCsvExporter::new().export(&[inv]).unwrap();
    let rows = parse_csv(&csv);
    assert_eq!(rows.len(), 2, "csv: {csv:?}");
    assert_eq!(rows[1][12], "PO\r42");
    assert!(
        csv.contains("\"PO\r42\""),
        "carriage return in reference must be quoted in raw CSV: {csv:?}"
    );
}
