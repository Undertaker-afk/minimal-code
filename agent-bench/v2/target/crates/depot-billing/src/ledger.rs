//! Double-entry ledger.
//!
//! Journal entries must balance (sum of debits equals sum of credits per
//! currency). The ledger supports account statements and trial balance reports.

use depot_core::{Currency, DomainError, DomainResult, Money, Timestamp};
use std::collections::BTreeMap;

/// Account classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccountKind {
    /// Assets (debit-normal).
    Asset,
    /// Liabilities (credit-normal).
    Liability,
    /// Equity (credit-normal).
    Equity,
    /// Revenue (credit-normal).
    Revenue,
    /// Expenses (debit-normal).
    Expense,
}

impl AccountKind {
    /// Returns true when debits increase the account.
    pub fn is_debit_normal(self) -> bool {
        matches!(self, Self::Asset | Self::Expense)
    }

    /// Stable label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Liability => "liability",
            Self::Equity => "equity",
            Self::Revenue => "revenue",
            Self::Expense => "expense",
        }
    }
}

/// Posting side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PostingSide {
    Debit,
    Credit,
}

impl PostingSide {
    /// Label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        }
    }
}

/// Ledger account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Account code, e.g. "1000".
    pub code: String,
    /// Human-readable name.
    pub name: String,
    /// Account kind.
    pub kind: AccountKind,
    /// Account currency.
    pub currency: Currency,
    /// Whether account is active.
    pub active: bool,
}

impl Account {
    /// Creates a validated account.
    pub fn new(
        code: impl Into<String>,
        name: impl Into<String>,
        kind: AccountKind,
        currency: Currency,
    ) -> DomainResult<Self> {
        let code = code.into();
        let name = name.into();
        validate_account_code(&code)?;
        if name.trim().is_empty() {
            return Err(DomainError::invalid("name", "account name must not be empty"));
        }
        Ok(Self {
            code,
            name,
            kind,
            currency,
            active: true,
        })
    }
}

fn validate_account_code(code: &str) -> DomainResult<()> {
    let ok = !code.is_empty()
        && code.len() <= 32
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !ok {
        return Err(DomainError::invalid(
            "code",
            format!("invalid account code {code:?}"),
        ));
    }
    Ok(())
}

/// A single line in a journal entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalLine {
    /// Account code.
    pub account_code: String,
    /// Debit or credit.
    pub side: PostingSide,
    /// Positive amount.
    pub amount: Money,
    /// Optional memo.
    pub memo: Option<String>,
}

impl JournalLine {
    /// Creates a validated journal line.
    pub fn new(
        account_code: impl Into<String>,
        side: PostingSide,
        amount: Money,
        memo: Option<String>,
    ) -> DomainResult<Self> {
        let account_code = account_code.into();
        validate_account_code(&account_code)?;
        if amount.minor <= 0 {
            return Err(DomainError::invalid(
                "amount",
                "journal line amount must be positive",
            ));
        }
        if let Some(m) = &memo {
            if m.trim().is_empty() {
                return Err(DomainError::invalid("memo", "memo must not be blank when present"));
            }
        }
        Ok(Self {
            account_code,
            side,
            amount,
            memo,
        })
    }

    /// Debit constructor.
    pub fn debit(account_code: impl Into<String>, amount: Money) -> DomainResult<Self> {
        Self::new(account_code, PostingSide::Debit, amount, None)
    }

    /// Credit constructor.
    pub fn credit(account_code: impl Into<String>, amount: Money) -> DomainResult<Self> {
        Self::new(account_code, PostingSide::Credit, amount, None)
    }
}

/// Immutable balanced journal entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    /// Entry identifier.
    pub id: String,
    /// Posting timestamp.
    pub posted_at: Timestamp,
    /// Description.
    pub description: String,
    /// External reference (invoice number, payment id, etc.).
    pub reference: Option<String>,
    /// Entry lines.
    pub lines: Vec<JournalLine>,
}

impl JournalEntry {
    /// Creates and validates a balanced journal entry.
    pub fn new(
        id: impl Into<String>,
        posted_at: Timestamp,
        description: impl Into<String>,
        reference: Option<String>,
        lines: Vec<JournalLine>,
    ) -> DomainResult<Self> {
        let id = id.into();
        let description = description.into();
        if id.trim().is_empty() {
            return Err(DomainError::invalid("id", "journal entry id must not be empty"));
        }
        if description.trim().is_empty() {
            return Err(DomainError::invalid(
                "description",
                "description must not be empty",
            ));
        }
        if lines.len() < 2 {
            return Err(DomainError::invalid(
                "lines",
                "journal entry must have at least two lines",
            ));
        }
        if let Some(r) = &reference {
            if r.trim().is_empty() {
                return Err(DomainError::invalid(
                    "reference",
                    "reference must not be blank when present",
                ));
            }
        }
        validate_balanced(&lines)?;
        Ok(Self {
            id,
            posted_at,
            description,
            reference,
            lines,
        })
    }

    /// Total debits for a currency.
    pub fn debit_total(&self, currency: Currency) -> DomainResult<Money> {
        sum_side(&self.lines, currency, PostingSide::Debit)
    }

    /// Total credits for a currency.
    pub fn credit_total(&self, currency: Currency) -> DomainResult<Money> {
        sum_side(&self.lines, currency, PostingSide::Credit)
    }
}

fn validate_balanced(lines: &[JournalLine]) -> DomainResult<()> {
    let mut totals: BTreeMap<Currency, (i64, i64)> = BTreeMap::new();
    for line in lines {
        let entry = totals.entry(line.amount.currency).or_insert((0, 0));
        match line.side {
            PostingSide::Debit => entry.0 += line.amount.minor,
            PostingSide::Credit => entry.1 += line.amount.minor,
        }
    }
    for (currency, (debits, credits)) in totals {
        if debits != credits {
            return Err(DomainError::invalid(
                "lines",
                format!(
                    "unbalanced journal entry for {}: debits={} credits={}",
                    currency.code(),
                    debits,
                    credits
                ),
            ));
        }
    }
    Ok(())
}

fn sum_side(lines: &[JournalLine], currency: Currency, side: PostingSide) -> DomainResult<Money> {
    let mut total = Money::zero(currency);
    for line in lines {
        if line.side == side && line.amount.currency == currency {
            total = total.checked_add(line.amount)?;
        }
    }
    Ok(total)
}

/// Account statement row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountStatementLine {
    /// Journal entry id.
    pub entry_id: String,
    /// Posting timestamp.
    pub posted_at: Timestamp,
    /// Entry description.
    pub description: String,
    /// Reference.
    pub reference: Option<String>,
    /// Side.
    pub side: PostingSide,
    /// Amount.
    pub amount: Money,
    /// Running balance in account currency (debit-normal sign convention by kind).
    pub running_balance: Money,
}

/// Trial balance row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialBalanceRow {
    /// Account code.
    pub account_code: String,
    /// Account name.
    pub account_name: String,
    /// Account kind.
    pub kind: AccountKind,
    /// Currency.
    pub currency: Currency,
    /// Debit total.
    pub debit_total: Money,
    /// Credit total.
    pub credit_total: Money,
    /// Net balance as debit minus credit.
    pub net_debit_minus_credit: Money,
}

/// In-memory double-entry ledger.
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    accounts: BTreeMap<String, Account>,
    entries: Vec<JournalEntry>,
}

impl Ledger {
    /// Creates an empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an account.
    pub fn add_account(&mut self, account: Account) -> DomainResult<()> {
        if self.accounts.contains_key(&account.code) {
            return Err(DomainError::Conflict(format!(
                "account {} already exists",
                account.code
            )));
        }
        self.accounts.insert(account.code.clone(), account);
        Ok(())
    }

    /// Gets an account by code.
    pub fn account(&self, code: &str) -> Option<&Account> {
        self.accounts.get(code)
    }

    /// Lists accounts.
    pub fn accounts(&self) -> impl Iterator<Item = &Account> {
        self.accounts.values()
    }

    /// Posts a balanced journal entry.
    pub fn post(&mut self, entry: JournalEntry) -> DomainResult<()> {
        if self.entries.iter().any(|e| e.id == entry.id) {
            return Err(DomainError::Conflict(format!(
                "journal entry {} already exists",
                entry.id
            )));
        }
        for line in &entry.lines {
            let account = self.accounts.get(&line.account_code).ok_or_else(|| {
                DomainError::not_found("account", line.account_code.clone())
            })?;
            if !account.active {
                return Err(DomainError::invalid(
                    "account_code",
                    format!("account {} is inactive", line.account_code),
                ));
            }
            if line.amount.currency != account.currency {
                return Err(DomainError::CurrencyMismatch {
                    left: account.currency.code().into(),
                    right: line.amount.currency.code().into(),
                });
            }
        }
        self.entries.push(entry);
        self.entries.sort_by(|a, b| a.posted_at.0.cmp(&b.posted_at.0).then_with(|| a.id.cmp(&b.id)));
        Ok(())
    }

    /// Returns all journal entries.
    pub fn entries(&self) -> &[JournalEntry] {
        &self.entries
    }

    /// Builds an account statement.
    pub fn account_statement(&self, account_code: &str) -> DomainResult<Vec<AccountStatementLine>> {
        let account = self
            .accounts
            .get(account_code)
            .ok_or_else(|| DomainError::not_found("account", account_code.to_string()))?;
        let mut running = Money::zero(account.currency);
        let mut out = Vec::new();
        for entry in &self.entries {
            for line in &entry.lines {
                if line.account_code != account_code {
                    continue;
                }
                running = apply_to_balance(running, account.kind, line.side, line.amount)?;
                out.push(AccountStatementLine {
                    entry_id: entry.id.clone(),
                    posted_at: entry.posted_at,
                    description: entry.description.clone(),
                    reference: entry.reference.clone(),
                    side: line.side,
                    amount: line.amount,
                    running_balance: running,
                });
            }
        }
        Ok(out)
    }

    /// Computes trial balance rows for all accounts.
    pub fn trial_balance(&self) -> DomainResult<Vec<TrialBalanceRow>> {
        let mut by_account: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
        for code in self.accounts.keys() {
            by_account.insert(code.as_str(), (0, 0));
        }
        for entry in &self.entries {
            for line in &entry.lines {
                let totals = by_account
                    .get_mut(line.account_code.as_str())
                    .ok_or_else(|| DomainError::not_found("account", line.account_code.clone()))?;
                match line.side {
                    PostingSide::Debit => totals.0 += line.amount.minor,
                    PostingSide::Credit => totals.1 += line.amount.minor,
                }
            }
        }
        let mut rows = Vec::with_capacity(self.accounts.len());
        for account in self.accounts.values() {
            let (debits, credits) = by_account.get(account.code.as_str()).copied().unwrap_or((0, 0));
            let debit_total = Money::new(debits, account.currency);
            let credit_total = Money::new(credits, account.currency);
            let net_debit_minus_credit = Money::new(debits - credits, account.currency);
            rows.push(TrialBalanceRow {
                account_code: account.code.clone(),
                account_name: account.name.clone(),
                kind: account.kind,
                currency: account.currency,
                debit_total,
                credit_total,
                net_debit_minus_credit,
            });
        }
        Ok(rows)
    }

    /// Verifies the ledger is balanced for every currency present.
    pub fn is_balanced(&self) -> DomainResult<bool> {
        let mut totals: BTreeMap<Currency, (i64, i64)> = BTreeMap::new();
        for entry in &self.entries {
            for line in &entry.lines {
                let t = totals.entry(line.amount.currency).or_insert((0, 0));
                match line.side {
                    PostingSide::Debit => t.0 += line.amount.minor,
                    PostingSide::Credit => t.1 += line.amount.minor,
                }
            }
        }
        Ok(totals.values().all(|(d, c)| d == c))
    }
}

fn apply_to_balance(
    current: Money,
    kind: AccountKind,
    side: PostingSide,
    amount: Money,
) -> DomainResult<Money> {
    if current.currency != amount.currency {
        return Err(DomainError::CurrencyMismatch {
            left: current.currency.code().into(),
            right: amount.currency.code().into(),
        });
    }
    let delta = match (kind.is_debit_normal(), side) {
        (true, PostingSide::Debit) => amount.minor,
        (true, PostingSide::Credit) => -amount.minor,
        (false, PostingSide::Debit) => -amount.minor,
        (false, PostingSide::Credit) => amount.minor,
    };
    Ok(Money::new(current.minor + delta, current.currency))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ledger() -> Ledger {
        let mut l = Ledger::new();
        l.add_account(Account::new("1000", "Cash", AccountKind::Asset, Currency::Eur).unwrap())
            .unwrap();
        l.add_account(Account::new("2000", "Revenue", AccountKind::Revenue, Currency::Eur).unwrap())
            .unwrap();
        l
    }

    #[test]
    fn posts_balanced_entry() {
        let mut l = ledger();
        let e = JournalEntry::new(
            "J1",
            Timestamp::from_millis(1),
            "sale",
            None,
            vec![
                JournalLine::debit("1000", Money::eur(119)).unwrap(),
                JournalLine::credit("2000", Money::eur(119)).unwrap(),
            ],
        )
        .unwrap();
        l.post(e).unwrap();
        assert!(l.is_balanced().unwrap());
        let tb = l.trial_balance().unwrap();
        assert_eq!(tb.len(), 2);
    }

    #[test]
    fn rejects_unbalanced() {
        let err = JournalEntry::new(
            "J1",
            Timestamp::from_millis(1),
            "bad",
            None,
            vec![
                JournalLine::debit("1000", Money::eur(100)).unwrap(),
                JournalLine::credit("2000", Money::eur(99)).unwrap(),
            ],
        )
        .unwrap_err();
        assert!(matches!(err, DomainError::Invalid { .. }));
    }
}
