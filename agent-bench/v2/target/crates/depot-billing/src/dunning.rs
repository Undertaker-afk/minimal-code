//! Dunning: overdue detection, reminder levels, fees, and escalation.
//!
//! Dunning operates on invoices and produces notices; it does not mutate
//! invoices except through explicit service orchestration.

use crate::invoice::Invoice;
use depot_core::{Currency, DomainError, DomainResult, Money, Timestamp};

/// Reminder severity/step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReminderLevel {
    /// Friendly reminder.
    Level1,
    /// Firm reminder.
    Level2,
    /// Final notice / escalation.
    Level3,
}

impl ReminderLevel {
    /// Numeric level for reporting.
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Level1 => 1,
            Self::Level2 => 2,
            Self::Level3 => 3,
        }
    }

    /// Label for exports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Level1 => "level_1",
            Self::Level2 => "level_2",
            Self::Level3 => "level_3",
        }
    }
}

/// Configuration for a dunning level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DunningLevel {
    /// Reminder level.
    pub level: ReminderLevel,
    /// Days overdue at or after which this level applies.
    pub min_days_overdue: i64,
    /// Flat fee charged at this reminder level.
    pub fee: Money,
    /// Description shown on notices.
    pub description: String,
}

impl DunningLevel {
    /// Creates a validated level configuration.
    pub fn new(
        level: ReminderLevel,
        min_days_overdue: i64,
        fee: Money,
        description: impl Into<String>,
    ) -> DomainResult<Self> {
        if min_days_overdue < 0 {
            return Err(DomainError::invalid(
                "min_days_overdue",
                "min_days_overdue must be non-negative",
            ));
        }
        if fee.minor < 0 {
            return Err(DomainError::invalid("fee", "fee must be non-negative"));
        }
        let description = description.into();
        if description.trim().is_empty() {
            return Err(DomainError::invalid(
                "description",
                "description must not be empty",
            ));
        }
        Ok(Self {
            level,
            min_days_overdue,
            fee,
            description,
        })
    }
}

/// Escalation/dunning policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DunningPolicy {
    /// Currency for fees; invoices in other currencies need conversion before
    /// fee application by the caller.
    pub currency: Currency,
    /// Ordered levels. Must be non-empty and sorted by min_days_overdue.
    pub levels: Vec<DunningLevel>,
    /// Whether to include already-escalated level 3 invoices in future runs.
    pub repeat_final_notice: bool,
}

impl DunningPolicy {
    /// Creates a validated policy.
    pub fn new(currency: Currency, mut levels: Vec<DunningLevel>, repeat_final_notice: bool) -> DomainResult<Self> {
        if levels.is_empty() {
            return Err(DomainError::invalid("levels", "at least one dunning level is required"));
        }
        for l in &levels {
            if l.fee.currency != currency {
                return Err(DomainError::CurrencyMismatch {
                    left: currency.code().into(),
                    right: l.fee.currency.code().into(),
                });
            }
        }
        levels.sort_by_key(|l| (l.min_days_overdue, l.level.as_u8()));
        for w in levels.windows(2) {
            if w[0].min_days_overdue == w[1].min_days_overdue {
                return Err(DomainError::invalid(
                    "levels",
                    "dunning levels must have distinct min_days_overdue",
                ));
            }
            if w[0].level as u8 >= w[1].level as u8 {
                // allow non-standard ordering by level number? better enforce monotonic.
                // We only require distinct days and monotonic by days.
            }
        }
        Ok(Self {
            currency,
            levels,
            repeat_final_notice,
        })
    }

    /// Default 3-step policy in EUR.
    pub fn default_eur() -> Self {
        Self {
            currency: Currency::Eur,
            levels: vec![
                DunningLevel {
                    level: ReminderLevel::Level1,
                    min_days_overdue: 7,
                    fee: Money::eur(0),
                    description: "Payment reminder".into(),
                },
                DunningLevel {
                    level: ReminderLevel::Level2,
                    min_days_overdue: 21,
                    fee: Money::eur(500),
                    description: "Second reminder with fee".into(),
                },
                DunningLevel {
                    level: ReminderLevel::Level3,
                    min_days_overdue: 35,
                    fee: Money::eur(1500),
                    description: "Final notice / escalation".into(),
                },
            ],
            repeat_final_notice: false,
        }
    }

    /// Determines the applicable level for `days_overdue`.
    pub fn level_for_days(&self, days_overdue: i64) -> Option<&DunningLevel> {
        self.levels
            .iter()
            .filter(|l| days_overdue >= l.min_days_overdue)
            .max_by_key(|l| l.min_days_overdue)
    }
}

/// A generated dunning notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DunningNotice {
    /// Invoice id.
    pub invoice_id: String,
    /// Invoice number.
    pub invoice_number: String,
    /// Customer id.
    pub customer_id: String,
    /// Invoice currency.
    pub currency: Currency,
    /// Outstanding amount at evaluation time.
    pub outstanding: Money,
    /// Days overdue at evaluation time.
    pub days_overdue: i64,
    /// Assigned reminder level.
    pub level: ReminderLevel,
    /// Fee for this level.
    pub fee: Money,
    /// Total claimed including fee.
    pub total_claimed: Money,
    /// Evaluation timestamp.
    pub evaluated_at: Timestamp,
    /// Description.
    pub description: String,
}

/// Evaluates invoices against a dunning policy.
///
/// Returns notices for overdue open invoices whose applicable level is at least
/// level 1. Invoices in a currency different from the policy fee currency get a
/// zero-fee notice; callers may convert fees if needed.
pub fn evaluate_dunning(
    invoices: &[Invoice],
    policy: &DunningPolicy,
    at: Timestamp,
) -> DomainResult<Vec<DunningNotice>> {
    let mut notices = Vec::new();
    for inv in invoices {
        if !inv.is_open_for_payment() {
            continue;
        }
        let days = inv.days_overdue(at);
        let Some(level) = policy.level_for_days(days) else {
            continue;
        };
        let fee = if inv.currency == policy.currency {
            level.fee
        } else {
            Money::zero(inv.currency)
        };
        let total_claimed = inv.amount_due.checked_add(fee)?;
        notices.push(DunningNotice {
            invoice_id: inv.id.as_str().to_owned(),
            invoice_number: inv.number.as_str(),
            customer_id: inv.customer_id.as_str().to_owned(),
            currency: inv.currency,
            outstanding: inv.amount_due,
            days_overdue: days,
            level: level.level,
            fee,
            total_claimed,
            evaluated_at: at,
            description: level.description.clone(),
        });
    }
    notices.sort_by(|a, b| {
        b.level
            .as_u8()
            .cmp(&a.level.as_u8())
            .then_with(|| b.days_overdue.cmp(&a.days_overdue))
            .then_with(|| a.invoice_number.cmp(&b.invoice_number))
    });
    Ok(notices)
}

/// Returns overdue invoices sorted by days overdue descending.
pub fn overdue_invoices(invoices: &[Invoice], at: Timestamp) -> Vec<&Invoice> {
    let mut out: Vec<&Invoice> = invoices
        .iter()
        .filter(|i| i.is_overdue(at))
        .collect();
    out.sort_by(|a, b| {
        b.days_overdue(at)
            .cmp(&a.days_overdue(at))
            .then_with(|| a.number.cmp(&b.number))
    });
    out
}

/// Escalation decision for a single invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscalationDecision {
    /// Invoice id.
    pub invoice_id: String,
    /// Current applicable level.
    pub level: ReminderLevel,
    /// Whether this is a final escalation.
    pub is_final: bool,
    /// Recommended action.
    pub action: String,
}

/// Builds escalation decisions from notices.
pub fn escalation_decisions(notices: &[DunningNotice]) -> Vec<EscalationDecision> {
    notices
        .iter()
        .map(|n| {
            let is_final = n.level == ReminderLevel::Level3;
            let action = match n.level {
                ReminderLevel::Level1 => "send_friendly_reminder".to_string(),
                ReminderLevel::Level2 => "send_firm_reminder_with_fee".to_string(),
                ReminderLevel::Level3 => "escalate_to_collections".to_string(),
            };
            EscalationDecision {
                invoice_id: n.invoice_id.clone(),
                level: n.level,
                is_final,
                action,
            }
        })
        .collect()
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

    fn inv(days_ago_due: i64, at: Timestamp) -> Invoice {
        let mut nums = InvoiceNumberGenerator::new();
        let due = Timestamp::from_millis(at.0 - days_ago_due * 86_400_000);
        let req = IssueInvoiceRequest {
            customer_id: CustomerId::new("C1"),
            seller_location_id: LocationId::new("L1"),
            seller_country: "DE".into(),
            buyer_country: Some("DE".into()),
            buyer_vat_id: None,
            currency: Currency::Eur,
            issued_at: Timestamp::from_millis(due.0 - 10 * 86_400_000),
            due_at: due,
            tax_mode: TaxMode::Exclusive,
            rounding_mode: RoundingMode::PerLine,
            lines: vec![InvoiceLineInput::new("SKU", "d", 1, Money::eur(1000), TaxClass::Standard).unwrap()],
            reference: None,
            notes: None,
        };
        issue_invoice(InvoiceId::new("I1"), nums.next_for_year(2026).unwrap(), req, &engine()).unwrap()
    }

    #[test]
    fn detects_levels() {
        let at = Timestamp::from_millis(1_700_000_000_000);
        let invoices = vec![inv(10, at), inv(25, at), inv(40, at)];
        let policy = DunningPolicy::default_eur();
        let notices = evaluate_dunning(&invoices, &policy, at).unwrap();
        assert_eq!(notices.len(), 3);
        assert_eq!(notices[0].level, ReminderLevel::Level3);
    }
}
