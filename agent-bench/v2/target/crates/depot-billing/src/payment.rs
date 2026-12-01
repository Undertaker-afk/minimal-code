//! Payment records, allocation, and customer credit.
//!
//! Payments are recorded against a customer and allocated to open invoices in
//! deterministic order (oldest open invoice first, by issue date then invoice
//! number). Overpayment becomes customer credit.

use crate::invoice::Invoice;
use depot_core::{Currency, CustomerId, DomainError, DomainResult, Money, Timestamp};
use std::collections::BTreeMap;

/// A recorded customer payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payment {
    /// Stable payment identifier.
    pub id: String,
    /// Customer who made the payment.
    pub customer_id: CustomerId,
    /// Payment amount (positive).
    pub amount: Money,
    /// Amount not yet allocated to invoices.
    pub unallocated_amount: Money,
    /// Payment timestamp.
    pub received_at: Timestamp,
    /// External reference (bank transfer id, card auth, etc.).
    pub reference: Option<String>,
    /// Free-form note.
    pub note: Option<String>,
}

impl Payment {
    /// Creates a validated payment.
    pub fn new(
        id: impl Into<String>,
        customer_id: CustomerId,
        amount: Money,
        received_at: Timestamp,
        reference: Option<String>,
        note: Option<String>,
    ) -> DomainResult<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(DomainError::invalid("id", "payment id must not be empty"));
        }
        if amount.minor <= 0 {
            return Err(DomainError::invalid(
                "amount",
                "payment amount must be positive",
            ));
        }
        for (name, value) in [("reference", &reference), ("note", &note)] {
            if let Some(v) = value {
                if v.trim().is_empty() {
                    return Err(DomainError::invalid(
                        name,
                        format!("{name} must not be blank when present"),
                    ));
                }
            }
        }
        Ok(Self {
            id,
            customer_id,
            amount,
            unallocated_amount: amount,
            received_at,
            reference,
            note,
        })
    }

    /// Returns true when the payment has unallocated funds.
    pub fn has_unallocated(&self) -> bool {
        self.unallocated_amount.minor > 0
    }
}

/// Allocation of part/all of a payment to an invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allocation {
    /// Payment id.
    pub payment_id: String,
    /// Invoice id.
    pub invoice_id: String,
    /// Invoice number string.
    pub invoice_number: String,
    /// Allocated amount.
    pub amount: Money,
    /// Allocation timestamp.
    pub allocated_at: Timestamp,
}

/// Result of allocating a payment across invoices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentAllocationResult {
    /// Allocations created, in application order.
    pub allocations: Vec<Allocation>,
    /// Amount allocated to invoices.
    pub allocated_total: Money,
    /// Amount converted to customer credit.
    pub credited_total: Money,
    /// Remaining unallocated amount on the payment (should be zero).
    pub unallocated_remaining: Money,
}

/// Customer credit balance from overpayments/credit notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerCredit {
    /// Customer id.
    pub customer_id: CustomerId,
    /// Credit currency.
    pub currency: Currency,
    /// Available credit balance.
    pub balance: Money,
    /// Audit entries: (timestamp, delta, reason).
    pub entries: Vec<CreditEntry>,
}

/// A credit ledger entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditEntry {
    /// When the entry was recorded.
    pub at: Timestamp,
    /// Positive for credit added, negative for credit consumed.
    pub delta: Money,
    /// Reason/reference.
    pub reason: String,
}

impl CustomerCredit {
    /// Creates an empty credit balance for a customer.
    pub fn new(customer_id: CustomerId, currency: Currency) -> Self {
        Self {
            customer_id,
            currency,
            balance: Money::zero(currency),
            entries: Vec::new(),
        }
    }

    /// Adds credit.
    pub fn add(&mut self, at: Timestamp, amount: Money, reason: impl Into<String>) -> DomainResult<()> {
        self.check_currency(amount)?;
        if amount.minor <= 0 {
            return Err(DomainError::invalid("amount", "credit amount must be positive"));
        }
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(DomainError::invalid("reason", "reason must not be empty"));
        }
        self.balance = self.balance.checked_add(amount)?;
        self.entries.push(CreditEntry { at, delta: amount, reason });
        Ok(())
    }

    /// Consumes available credit, up to `amount` or current balance.
    ///
    /// Returns the consumed amount.
    pub fn consume_up_to(
        &mut self,
        at: Timestamp,
        amount: Money,
        reason: impl Into<String>,
    ) -> DomainResult<Money> {
        self.check_currency(amount)?;
        if amount.minor <= 0 {
            return Err(DomainError::invalid("amount", "consume amount must be positive"));
        }
        let consume_minor = amount.minor.min(self.balance.minor);
        if consume_minor == 0 {
            return Ok(Money::zero(self.currency));
        }
        let consumed = Money::new(consume_minor, self.currency);
        self.balance = self.balance.checked_sub(consumed)?;
        self.entries.push(CreditEntry {
            at,
            delta: Money::new(-consume_minor, self.currency),
            reason: reason.into(),
        });
        Ok(consumed)
    }

    fn check_currency(&self, amount: Money) -> DomainResult<()> {
        if amount.currency != self.currency {
            return Err(DomainError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: amount.currency.code().into(),
            });
        }
        Ok(())
    }
}

/// Allocates a payment to open invoices, oldest open first.
///
/// Invoice ordering: `issued_at` ascending, then `number` ascending, then id as
/// final tie-breaker. Only invoices for the same customer and currency with
/// open status and positive `amount_due` are eligible.
pub fn allocate_payment(
    payment: &mut Payment,
    invoices: &mut [Invoice],
    credit: Option<&mut CustomerCredit>,
    at: Timestamp,
) -> DomainResult<PaymentAllocationResult> {
    if !payment.has_unallocated() {
        return Ok(PaymentAllocationResult {
            allocations: Vec::new(),
            allocated_total: Money::zero(payment.amount.currency),
            credited_total: Money::zero(payment.amount.currency),
            unallocated_remaining: payment.unallocated_amount,
        });
    }

    let mut eligible: Vec<usize> = invoices
        .iter()
        .enumerate()
        .filter(|(_, inv)| {
            inv.customer_id == payment.customer_id
                && inv.currency == payment.amount.currency
                && inv.is_open_for_payment()
        })
        .map(|(i, _)| i)
        .collect();

    eligible.sort_by(|a, b| compare_invoices_for_allocation(&invoices[*a], &invoices[*b]));

    let mut allocations = Vec::new();
    let mut allocated_total = Money::zero(payment.amount.currency);
    let mut remaining = payment.unallocated_amount;

    for idx in eligible {
        if remaining.minor <= 0 {
            break;
        }
        let inv = &mut invoices[idx];
        let alloc_minor = remaining.minor.min(inv.amount_due.minor);
        if alloc_minor <= 0 {
            continue;
        }
        let alloc_amount = Money::new(alloc_minor, payment.amount.currency);
        inv.apply_payment(alloc_amount)?;
        remaining = Money::new(remaining.minor - alloc_minor, remaining.currency);
        allocated_total = allocated_total.checked_add(alloc_amount)?;
        allocations.push(Allocation {
            payment_id: payment.id.clone(),
            invoice_id: inv.id.as_str().to_owned(),
            invoice_number: inv.number.as_str(),
            amount: alloc_amount,
            allocated_at: at,
        });
    }

    let mut credited_total = Money::zero(payment.amount.currency);
    if remaining.minor > 0 {
        if let Some(credit) = credit {
            if credit.customer_id != payment.customer_id {
                return Err(DomainError::invalid(
                    "credit",
                    "credit account belongs to a different customer",
                ));
            }
            credit.add(
                at,
                remaining,
                format!("overpayment from payment {}", payment.id),
            )?;
            credited_total = remaining;
            remaining = Money::zero(payment.amount.currency);
        }
    }

    payment.unallocated_amount = remaining;
    Ok(PaymentAllocationResult {
        allocations,
        allocated_total,
        credited_total,
        unallocated_remaining: remaining,
    })
}

fn compare_invoices_for_allocation(a: &Invoice, b: &Invoice) -> std::cmp::Ordering {
    a.issued_at
        .0
        .cmp(&b.issued_at.0)
        .then_with(|| a.number.cmp(&b.number))
        .then_with(|| a.id.as_str().cmp(b.id.as_str()))
}

/// In-memory payment store for a billing service.
#[derive(Debug, Default, Clone)]
pub struct PaymentStore {
    payments: BTreeMap<String, Payment>,
}

impl PaymentStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a payment; rejects duplicate ids.
    pub fn insert(&mut self, payment: Payment) -> DomainResult<()> {
        if self.payments.contains_key(&payment.id) {
            return Err(DomainError::Conflict(format!(
                "payment {} already exists",
                payment.id
            )));
        }
        self.payments.insert(payment.id.clone(), payment);
        Ok(())
    }

    /// Gets a payment by id.
    pub fn get(&self, id: &str) -> Option<&Payment> {
        self.payments.get(id)
    }

    /// Gets a mutable payment by id.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Payment> {
        self.payments.get_mut(id)
    }

    /// Lists payments for a customer.
    pub fn for_customer(&self, customer_id: &CustomerId) -> Vec<&Payment> {
        self.payments
            .values()
            .filter(|p| &p.customer_id == customer_id)
            .collect()
    }

    /// Returns all payments.
    pub fn values(&self) -> impl Iterator<Item = &Payment> {
        self.payments.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::{
        issue_invoice, InvoiceLineInput, InvoiceNumberGenerator, IssueInvoiceRequest, TaxMode,
    };
    use crate::tax::{RoundingMode, TaxClass, TaxEngine, TaxRule};
    use depot_core::{Currency, InvoiceId, LocationId, Timestamp};

    fn engine() -> TaxEngine {
        let mut e = TaxEngine::new();
        e.register_rule(TaxRule::new("DE", TaxClass::Standard, 1900, "std").unwrap());
        e
    }

    fn make_invoice(num: &mut InvoiceNumberGenerator, id: &str, cust: &str, issued: i64, due: i64, amount: i64) -> Invoice {
        let req = IssueInvoiceRequest {
            customer_id: CustomerId::new(cust),
            seller_location_id: LocationId::new("LOC-1"),
            seller_country: "DE".into(),
            buyer_country: Some("DE".into()),
            buyer_vat_id: None,
            currency: Currency::Eur,
            issued_at: Timestamp::from_millis(issued),
            due_at: Timestamp::from_millis(due),
            tax_mode: TaxMode::Exclusive,
            rounding_mode: RoundingMode::PerLine,
            lines: vec![InvoiceLineInput::new("SKU", "d", 1, Money::eur(amount), TaxClass::Standard).unwrap()],
            reference: None,
            notes: None,
        };
        issue_invoice(InvoiceId::new(id), num.next_for_year(2026).unwrap(), req, &engine()).unwrap()
    }

    #[test]
    fn allocates_oldest_first_and_credits_overpayment() {
        let mut nums = InvoiceNumberGenerator::new();
        let mut inv1 = make_invoice(&mut nums, "I1", "C1", 100, 200, 1000); // gross 1190
        let mut inv2 = make_invoice(&mut nums, "I2", "C1", 50, 200, 500);   // gross 595, older
        let mut invoices = vec![inv1, inv2];
        let mut payment = Payment::new(
            "P1",
            CustomerId::new("C1"),
            Money::eur(2000),
            Timestamp::from_millis(150),
            None,
            None,
        )
        .unwrap();
        let mut credit = CustomerCredit::new(CustomerId::new("C1"), Currency::Eur);
        let res = allocate_payment(&mut payment, &mut invoices, Some(&mut credit), Timestamp::from_millis(150)).unwrap();
        assert_eq!(res.allocations.len(), 2);
        assert_eq!(res.allocations[0].invoice_id, "I2");
        assert_eq!(res.allocated_total, Money::eur(1785));
        assert_eq!(res.credited_total, Money::eur(215));
        assert_eq!(credit.balance, Money::eur(215));
        assert_eq!(invoices[1].status, crate::invoice::InvoiceStatus::Paid);
        assert_eq!(invoices[0].status, crate::invoice::InvoiceStatus::Paid);
    }
}
