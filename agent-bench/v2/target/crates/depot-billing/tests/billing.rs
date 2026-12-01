use depot_billing::currency::{ExchangeRate, FxRateTable};
use depot_billing::dunning::{evaluate_dunning, DunningPolicy, ReminderLevel};
use depot_billing::invoice::{
    create_credit_note, issue_invoice, InvoiceLineInput, InvoiceNumber, InvoiceNumberGenerator,
    InvoiceStatus, IssueInvoiceRequest, TaxMode,
};
use depot_billing::ledger::{Account, AccountKind, JournalEntry, JournalLine, Ledger};
use depot_billing::payment::{allocate_payment, CustomerCredit, Payment};
use depot_billing::report::{InvoiceCsvExporter, MonthBucket, RevenueReport};
use depot_billing::service::BillingService;
use depot_billing::tax::{
    is_reverse_charge, validate_vat_id, PriceMode, RoundingMode, TaxClass, TaxEngine, TaxRule,
};
use depot_core::{Currency, CustomerId, DomainError, InvoiceId, LocationId, Money, Timestamp};

fn eur(minor: i64) -> Money {
    Money::new(minor, Currency::Eur)
}

fn usd(minor: i64) -> Money {
    Money::new(minor, Currency::Usd)
}

fn de_engine() -> TaxEngine {
    let mut e = TaxEngine::new();
    e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "DE standard VAT").unwrap());
    e.register_rule(TaxRule::new("DE", TaxClass::Reduced, 700, "DE reduced VAT").unwrap());
    e.register_rule(TaxRule::new("DE", TaxClass::Zero, 0, "DE zero VAT").unwrap());
    e.register_rule(TaxRule::new("FR", TaxClass::Standard, 2000, "FR standard VAT").unwrap());
    e
}

fn sample_request() -> IssueInvoiceRequest {
    IssueInvoiceRequest {
        customer_id: CustomerId::new("CUST-1"),
        seller_location_id: LocationId::new("LOC-DE-1"),
        seller_country: "DE".into(),
        buyer_country: Some("DE".into()),
        buyer_vat_id: None,
        currency: Currency::Eur,
        issued_at: Timestamp::from_millis(1_767_225_600_000), // 2026-01-01
        due_at: Timestamp::from_millis(1_767_225_600_000 + 30 * 86_400_000),
        tax_mode: TaxMode::Exclusive,
        rounding_mode: RoundingMode::PerLine,
        lines: vec![InvoiceLineInput::new(
            "SKU-1",
            "Widget",
            2,
            eur(1000),
            TaxClass::Standard,
        )
        .unwrap()],
        reference: None,
        notes: None,
    }
}

#[test]
fn invoice_number_format_and_parse() {
    let n = InvoiceNumber::new(2026, 123).unwrap();
    assert_eq!(n.as_str(), "INV-2026-000123");
    assert_eq!(n.to_string(), "INV-2026-000123");
    let parsed = InvoiceNumber::parse("INV-2026-000123").unwrap();
    assert_eq!(parsed, n);
    assert!(InvoiceNumber::parse("INV-26-1").is_err());
    assert!(InvoiceNumber::parse("BAD-2026-000001").is_err());
    assert!(InvoiceNumber::new(2026, 0).is_err());
}

#[test]
fn invoice_number_generator_yearly_sequence() {
    let mut g = InvoiceNumberGenerator::new();
    let n1 = g.next_for_year(2026).unwrap();
    let n2 = g.next_for_year(2026).unwrap();
    let n3 = g.next_for_year(2027).unwrap();
    assert_eq!(n1.as_str(), "INV-2026-000001");
    assert_eq!(n2.as_str(), "INV-2026-000002");
    assert_eq!(n3.as_str(), "INV-2027-000001");
    assert_eq!(g.peek_next_seq(2026), 1); // year changed, peek resets? no - generator moved to 2027
    assert_eq!(g.peek_next_seq(2027), 2);
}

#[test]
fn issue_invoice_computes_totals() {
    let mut g = InvoiceNumberGenerator::new();
    let req = sample_request();
    let inv = issue_invoice(InvoiceId::new("INV-1"), g.next_for_year(2026).unwrap(), req, &de_engine()).unwrap();
    assert_eq!(inv.status, InvoiceStatus::Issued);
    assert_eq!(inv.number.as_str(), "INV-2026-000001");
    assert_eq!(inv.net_total, eur(2000));
    assert_eq!(inv.tax_total, eur(380));
    assert_eq!(inv.gross_total, eur(2380));
    assert_eq!(inv.amount_due, eur(2380));
    assert_eq!(inv.lines.len(), 1);
    assert_eq!(inv.lines[0].rate_bps, 1900);
}

#[test]
fn invoice_void_and_credit_note() {
    let mut g = InvoiceNumberGenerator::new();
    let mut inv = issue_invoice(InvoiceId::new("INV-1"), g.next_for_year(2026).unwrap(), sample_request(), &de_engine()).unwrap();
    inv.void(Timestamp::from_millis(1_767_225_700_000), "mistake").unwrap();
    assert_eq!(inv.status, InvoiceStatus::Voided);
    assert!(inv.amount_due.is_zero());

    let mut inv2 = issue_invoice(InvoiceId::new("INV-2"), g.next_for_year(2026).unwrap(), sample_request(), &de_engine()).unwrap();
    let cn = create_credit_note(
        &mut inv2,
        "CN-1",
        Timestamp::from_millis(1_767_225_800_000),
        "damaged goods",
        eur(500),
        eur(0),
    )
    .unwrap();
    assert_eq!(cn.amount, eur(500));
    assert_eq!(inv2.credit_note_ids, vec!["CN-1".to_string()]);

    let err = create_credit_note(
        &mut inv2,
        "CN-2",
        Timestamp::from_millis(1_767_225_900_000),
        "too much",
        eur(3000),
        eur(500),
    )
    .unwrap_err();
    assert!(matches!(err, DomainError::Invalid { .. }));
}

#[test]
fn void_rejects_paid_invoice() {
    let mut g = InvoiceNumberGenerator::new();
    let mut inv = issue_invoice(InvoiceId::new("INV-1"), g.next_for_year(2026).unwrap(), sample_request(), &de_engine()).unwrap();
    inv.apply_payment(eur(2380)).unwrap();
    let err = inv.void(Timestamp::from_millis(1), "nope").unwrap_err();
    assert!(matches!(err, DomainError::InvalidTransition { .. } | DomainError::Conflict(_)));
}

#[test]
fn tax_engine_exclusive_inclusive_reverse_charge() {
    let e = de_engine();
    let ex = e
        .compute_line("DE", TaxClass::Standard, eur(10_000), PriceMode::Exclusive, None, None)
        .unwrap();
    assert_eq!(ex.net, eur(10_000));
    assert_eq!(ex.tax, eur(1_900));
    assert_eq!(ex.gross, eur(11_900));

    let inc = e
        .compute_line("DE", TaxClass::Standard, eur(11_900), PriceMode::Inclusive, None, None)
        .unwrap();
    assert_eq!(inc.net, eur(10_000));
    assert_eq!(inc.tax, eur(1_900));
    assert_eq!(inc.gross, eur(11_900));

    let rev = e
        .compute_line(
            "DE",
            TaxClass::Standard,
            eur(10_000),
            PriceMode::Exclusive,
            Some("FR"),
            Some("FR12345678901"),
        )
        .unwrap();
    assert!(rev.reverse_charge);
    assert_eq!(rev.rate_bps, 0);
    assert_eq!(rev.tax, eur(0));
    assert_eq!(rev.gross, eur(10_000));
}

#[test]
fn vat_id_validation_and_reverse_charge_rules() {
    assert!(validate_vat_id("DE123456789").is_ok());
    assert!(validate_vat_id(" FR 12 345678901 ").is_ok());
    assert!(validate_vat_id("123").is_err());
    assert!(validate_vat_id("1A1234567").is_err());

    assert!(is_reverse_charge("DE", Some("FR"), Some("FR12345678901")).unwrap());
    assert!(!is_reverse_charge("DE", Some("DE"), Some("DE123456789")).unwrap());
    assert!(!is_reverse_charge("DE", Some("US"), Some("US123456789")).unwrap());
    assert!(!is_reverse_charge("DE", Some("FR"), None).unwrap());
}

#[test]
fn per_invoice_rounding_keeps_total_consistent() {
    let mut e = TaxEngine::new();
    e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "std").unwrap());
    let lines = vec![
        (eur(1), TaxClass::Standard),
        (eur(1), TaxClass::Standard),
        (eur(1), TaxClass::Standard),
    ];
    let comp = e
        .compute_invoice("DE", &lines, PriceMode::Exclusive, RoundingMode::PerInvoice, None, None)
        .unwrap();
    assert_eq!(comp.net_total, eur(3));
    assert_eq!(comp.tax_total, eur(1));
    assert_eq!(comp.gross_total, eur(4));
    let line_tax_sum: i64 = comp.lines.iter().map(|l| l.tax.minor).sum();
    assert_eq!(line_tax_sum, comp.tax_total.minor);
    let line_gross_sum: i64 = comp.lines.iter().map(|l| l.gross.minor).sum();
    assert_eq!(line_gross_sum, comp.gross_total.minor);
}

#[test]
fn fx_rate_table_as_of_and_conversion() {
    let mut fx = FxRateTable::new();
    fx.insert(ExchangeRate::new(Currency::Eur, Currency::Usd, 1_100_000, Timestamp::from_millis(100), Some("ecb".into())).unwrap())
        .unwrap();
    fx.insert(ExchangeRate::new(Currency::Eur, Currency::Usd, 1_200_000, Timestamp::from_millis(200), None).unwrap())
        .unwrap();

    let at_150 = fx.convert(eur(10_000), Currency::Usd, Timestamp::from_millis(150)).unwrap();
    let at_250 = fx.convert(eur(10_000), Currency::Usd, Timestamp::from_millis(250)).unwrap();
    assert_eq!(at_150, usd(11_000));
    assert_eq!(at_250, usd(12_000));

    let same = fx.convert(eur(123), Currency::Eur, Timestamp::from_millis(999)).unwrap();
    assert_eq!(same, eur(123));

    let err = fx.convert(eur(100), Currency::Gbp, Timestamp::from_millis(150)).unwrap_err();
    assert!(matches!(err, DomainError::NotFound { .. }));
}

#[test]
fn fx_bidirectional_insert() {
    let mut fx = FxRateTable::new();
    fx.insert_bidirectional(ExchangeRate::new(Currency::Eur, Currency::Usd, 1_250_000, Timestamp::from_millis(10), None).unwrap())
        .unwrap();
    let converted = fx.convert(eur(100), Currency::Usd, Timestamp::from_millis(10)).unwrap();
    let eur_back = fx.convert(converted, Currency::Eur, Timestamp::from_millis(10)).unwrap();
    assert_eq!(converted, usd(125));
    assert_eq!(eur_back.minor, 100);
}

#[test]
fn payment_allocation_oldest_first_partial_and_overpayment() {
    let mut g = InvoiceNumberGenerator::new();
    let inv_old = issue_invoice(
        InvoiceId::new("I-OLD"),
        g.next_for_year(2026).unwrap(),
        IssueInvoiceRequest {
            issued_at: Timestamp::from_millis(100),
            due_at: Timestamp::from_millis(200),
            ..sample_request()
        },
        &de_engine(),
    )
    .unwrap();
    let inv_new = issue_invoice(
        InvoiceId::new("I-NEW"),
        g.next_for_year(2026).unwrap(),
        IssueInvoiceRequest {
            issued_at: Timestamp::from_millis(150),
            due_at: Timestamp::from_millis(250),
            ..sample_request()
        },
        &de_engine(),
    )
    .unwrap();
    let mut invoices = vec![inv_new.clone(), inv_old.clone()];

    let mut p = Payment::new(
        "P1",
        CustomerId::new("CUST-1"),
        eur(3000),
        Timestamp::from_millis(160),
        Some("bank-1".into()),
        None,
    )
    .unwrap();
    let mut credit = CustomerCredit::new(CustomerId::new("CUST-1"), Currency::Eur);
    let res = allocate_payment(&mut p, &mut invoices, Some(&mut credit), Timestamp::from_millis(160)).unwrap();

    assert_eq!(res.allocations.len(), 2);
    assert_eq!(res.allocations[0].invoice_id, "I-OLD");
    assert_eq!(res.allocations[1].invoice_id, "I-NEW");
    assert_eq!(res.allocated_total, eur(3000));
    assert_eq!(res.credited_total, eur(0));
    assert_eq!(res.unallocated_remaining, eur(0));

    let old = invoices.iter().find(|i| i.id.as_str() == "I-OLD").unwrap();
    let new = invoices.iter().find(|i| i.id.as_str() == "I-NEW").unwrap();
    assert_eq!(old.status, InvoiceStatus::Paid);
    assert_eq!(new.status, InvoiceStatus::PartiallyPaid);
    assert_eq!(new.amount_due, eur(1760));

    // overpayment case
    let mut invoices2 = vec![issue_invoice(
        InvoiceId::new("I3"),
        g.next_for_year(2026).unwrap(),
        sample_request(),
        &de_engine(),
    )
    .unwrap()];
    let mut p2 = Payment::new("P2", CustomerId::new("CUST-1"), eur(5000), Timestamp::from_millis(160), None, None).unwrap();
    let mut credit2 = CustomerCredit::new(CustomerId::new("CUST-1"), Currency::Eur);
    let res2 = allocate_payment(&mut p2, &mut invoices2, Some(&mut credit2), Timestamp::from_millis(160)).unwrap();
    assert_eq!(res2.allocated_total, eur(2380));
    assert_eq!(res2.credited_total, eur(2620));
    assert_eq!(credit2.balance, eur(2620));
    assert_eq!(invoices2[0].status, InvoiceStatus::Paid);
}

#[test]
fn dunning_detects_overdue_and_escalates() {
    let mut g = InvoiceNumberGenerator::new();
    let e = de_engine();
    let mut inv = issue_invoice(
        InvoiceId::new("I1"),
        g.next_for_year(2026).unwrap(),
        IssueInvoiceRequest {
            issued_at: Timestamp::from_millis(0),
            due_at: Timestamp::from_millis(10 * 86_400_000),
            ..sample_request()
        },
        &e,
    )
    .unwrap();
    let at = Timestamp::from_millis(50 * 86_400_000);
    assert!(inv.is_overdue(at));
    assert_eq!(inv.days_overdue(at), 40);

    let policy = DunningPolicy::default_eur();
    let notices = evaluate_dunning(&[inv.clone()], &policy, at).unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].level, ReminderLevel::Level3);
    assert_eq!(notices[0].fee, eur(1500));
    assert_eq!(notices[0].total_claimed, Money::eur(inv.amount_due.minor + 1500));

    // paid invoice should not be dunned
    inv.apply_payment(inv.amount_due).unwrap();
    let notices2 = evaluate_dunning(&[inv], &policy, at).unwrap();
    assert!(notices2.is_empty());
}

#[test]
fn ledger_rejects_unbalanced_and_reports_trial_balance() {
    let mut ledger = Ledger::new();
    ledger.add_account(Account::new("1000", "Cash", AccountKind::Asset, Currency::Eur).unwrap()).unwrap();
    ledger.add_account(Account::new("4000", "Revenue", AccountKind::Revenue, Currency::Eur).unwrap()).unwrap();
    ledger.add_account(Account::new("2200", "Tax Payable", AccountKind::Liability, Currency::Eur).unwrap()).unwrap();

    let bad = JournalEntry::new(
        "J1",
        Timestamp::from_millis(1),
        "bad",
        None,
        vec![
            JournalLine::debit("1000", eur(100)).unwrap(),
            JournalLine::credit("4000", eur(90)).unwrap(),
        ],
    );
    assert!(matches!(bad, Err(DomainError::Invalid { .. })));

    let good = JournalEntry::new(
        "J1",
        Timestamp::from_millis(1),
        "sale",
        Some("INV-2026-000001".into()),
        vec![
            JournalLine::debit("1000", eur(119)).unwrap(),
            JournalLine::credit("4000", eur(100)).unwrap(),
            JournalLine::credit("2200", eur(19)).unwrap(),
        ],
    )
    .unwrap();
    ledger.post(good).unwrap();
    assert!(ledger.is_balanced().unwrap());

    let tb = ledger.trial_balance().unwrap();
    let cash = tb.iter().find(|r| r.account_code == "1000").unwrap();
    assert_eq!(cash.debit_total, eur(119));
    assert_eq!(cash.credit_total, eur(0));
    let rev = tb.iter().find(|r| r.account_code == "4000").unwrap();
    assert_eq!(rev.credit_total, eur(100));

    let stmt = ledger.account_statement("1000").unwrap();
    assert_eq!(stmt.len(), 1);
    assert_eq!(stmt[0].running_balance, eur(119));
}

#[test]
fn ledger_account_statement_reflects_normal_balance() {
    let mut ledger = Ledger::new();
    ledger.add_account(Account::new("1000", "Cash", AccountKind::Asset, Currency::Eur).unwrap()).unwrap();
    ledger.add_account(Account::new("2000", "Loan", AccountKind::Liability, Currency::Eur).unwrap()).unwrap();
    ledger
        .post(
            JournalEntry::new(
                "J1",
                Timestamp::from_millis(1),
                "loan",
                None,
                vec![
                    JournalLine::debit("1000", eur(1000)).unwrap(),
                    JournalLine::credit("2000", eur(1000)).unwrap(),
                ],
            )
            .unwrap(),
        )
        .unwrap();
    let cash = ledger.account_statement("1000").unwrap();
    let loan = ledger.account_statement("2000").unwrap();
    assert_eq!(cash.last().unwrap().running_balance, eur(1000));
    assert_eq!(loan.last().unwrap().running_balance, eur(1000));
}

#[test]
fn revenue_report_groups_by_month_and_currency() {
    let mut g = InvoiceNumberGenerator::new();
    let e = de_engine();
    let inv1 = issue_invoice(
        InvoiceId::new("I1"),
        g.next_for_year(2026).unwrap(),
        IssueInvoiceRequest {
            issued_at: Timestamp::from_millis(1_767_225_600_000), // 2026-01-01
            due_at: Timestamp::from_millis(1_767_225_600_000 + 86_400_000),
            ..sample_request()
        },
        &e,
    )
    .unwrap();
    let inv2 = issue_invoice(
        InvoiceId::new("I2"),
        g.next_for_year(2026).unwrap(),
        IssueInvoiceRequest {
            issued_at: Timestamp::from_millis(1_769_904_000_000), // 2026-02-01
            due_at: Timestamp::from_millis(1_769_904_000_000 + 86_400_000),
            ..sample_request()
        },
        &e,
    )
    .unwrap();
    let mut voided = issue_invoice(
        InvoiceId::new("I3"),
        g.next_for_year(2026).unwrap(),
        sample_request(),
        &e,
    )
    .unwrap();
    voided.void(Timestamp::from_millis(1_767_225_700_000), "x").unwrap();

    let report = RevenueReport::from_invoices(&[inv1, inv2, voided]).unwrap();
    assert_eq!(report.by_month.len(), 2);
    assert_eq!(report.by_currency.len(), 1);
    let total = report.total_for_currency(Currency::Eur).unwrap();
    assert_eq!(total.invoice_count, 2);
    assert_eq!(total.gross_total, eur(4760));
}

#[test]
fn csv_export_quotes_and_escapes() {
    let mut g = InvoiceNumberGenerator::new();
    let mut req = sample_request();
    req.reference = Some("PO, \"special\"\nline".into());
    req.lines = vec![InvoiceLineInput::new("SKU-1", "Widget, \"big\"", 1, eur(1000), TaxClass::Standard).unwrap()];
    let inv = issue_invoice(InvoiceId::new("I1"), g.next_for_year(2026).unwrap(), req, &de_engine()).unwrap();
    let exporter = InvoiceCsvExporter::new();
    let csv = exporter.export(&[inv.clone()]).unwrap();
    assert!(csv.contains("invoice_id,invoice_number"));
    assert!(csv.contains("\"PO, \"\"special\"\"\nline\""));

    let line_csv = exporter.export_lines(&[inv]).unwrap();
    assert!(line_csv.contains("\"Widget, \"\"big\"\"\""));
}

#[test]
fn month_bucket_from_timestamp() {
    let b = MonthBucket::from_timestamp(Timestamp::from_millis(1_767_225_600_000)); // 2026-01-01
    assert_eq!(b.year, 2026);
    assert_eq!(b.month, 1);
    assert_eq!(b.label(), "2026-01");
}

#[test]
fn billing_service_facade_end_to_end() {
    let mut svc = BillingService::new(Currency::Eur).unwrap();
    svc.tax_engine_mut()
        .register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "DE std").unwrap());

    let inv = svc.issue_invoice("INV-001", sample_request()).unwrap();
    assert_eq!(inv.number.as_str(), "INV-2026-000001");
    assert_eq!(svc.invoice("INV-001").unwrap().gross_total, eur(2380));

    let payment = Payment::new(
        "PAY-1",
        CustomerId::new("CUST-1"),
        eur(2500),
        Timestamp::from_millis(1_767_225_700_000),
        None,
        None,
    )
    .unwrap();
    let alloc = svc.record_payment(payment).unwrap();
    assert_eq!(alloc.allocated_total, eur(2380));
    assert_eq!(alloc.credited_total, eur(120));

    let report = svc.revenue_report().unwrap();
    let total = report.total_for_currency(Currency::Eur).unwrap();
    assert_eq!(total.gross_total, eur(2380));

    let csv = svc.export_invoices_csv().unwrap();
    assert!(csv.contains("INV-2026-000001"));

    let notices = svc
        .evaluate_dunning(Timestamp::from_millis(1_767_225_600_000 + 60 * 86_400_000))
        .unwrap();
    assert!(notices.is_empty(), "paid invoice should not be overdue");

    let tb = svc.trial_balance().unwrap();
    assert!(!tb.is_empty());
    assert!(svc.ledger().is_balanced().unwrap());
}

#[test]
fn billing_service_void_and_credit_note() {
    let mut svc = BillingService::new(Currency::Eur).unwrap();
    svc.tax_engine_mut()
        .register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "DE std").unwrap());
    let inv = svc.issue_invoice("INV-001", sample_request()).unwrap();
    svc.void_invoice("INV-001", Timestamp::from_millis(inv.issued_at.0 + 1000), "bad")
        .unwrap();
    let inv = svc.invoice("INV-001").unwrap();
    assert_eq!(inv.status, InvoiceStatus::Voided);
    assert!(svc.ledger().is_balanced().unwrap());

    // credit note on a fresh invoice
    let inv2 = svc.issue_invoice("INV-002", sample_request()).unwrap();
    let cn = svc
        .issue_credit_note(
            "CN-1",
            "INV-002",
            Timestamp::from_millis(inv2.issued_at.0 + 2000),
            "return",
            eur(100),
        )
        .unwrap();
    assert_eq!(cn.amount, eur(100));
    let credit = svc.customer_credit("CUST-1", Currency::Eur).unwrap();
    assert!(credit.balance.minor >= 100);
    assert!(svc.ledger().is_balanced().unwrap());
}
