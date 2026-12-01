//! Price lists, tiered prices, customer-group overrides, validity windows, deterministic resolution.

use crate::{Currency, DomainError, DomainResult, Money, Timestamp};

/// A single price point with optional customer group, minimum subtotal, and validity window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceTag {
    pub currency: Currency,
    pub amount: Money,
    pub customer_group: Option<String>,
    pub min_qty: u32,
    pub valid_from: Timestamp,
    pub valid_until: Option<Timestamp>,
}

impl PriceTag {
    pub fn new(
        currency: Currency,
        amount: Money,
        customer_group: Option<impl Into<String>>,
        min_qty: u32,
        valid_from: Timestamp,
        valid_until: Option<Timestamp>,
    ) -> DomainResult<Self> {
        if amount.currency != currency {
            return Err(DomainError::invalid(
                "amount",
                format!("amount currency {:?} does not match price currency {:?}", amount.currency, currency),
            ));
        }
        if amount.is_negative() {
            return Err(DomainError::invalid("amount", "price amount must be non-negative"));
        }
        if let Some(until) = valid_until {
            if until < valid_from {
                return Err(DomainError::invalid(
                    "validity",
                    "valid_until must be >= valid_from",
                ));
            }
        }
        Ok(PriceTag {
            currency,
            amount,
            customer_group: customer_group.map(|s| s.into()),
            min_qty,
            valid_from,
            valid_until,
        })
    }

    pub fn is_valid_at(&self, at: Timestamp) -> bool {
        at >= self.valid_from && self.valid_until.map_or(true, |u| at <= u)
    }

    pub fn matches_group(&self, group: Option<&str>) -> bool {
        match (&self.customer_group, group) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        }
    }
}

/// A price list for a specific currency.
#[derive(Debug, Clone)]
pub struct PriceList {
    pub currency: Currency,
    // key: (valid_from, seq) - seq for stable insertion; we keep a Vec for simplicity
    prices: Vec<PriceTag>,
}

impl PriceList {
    pub fn new(currency: Currency) -> Self {
        Self {
            currency,
            prices: Vec::new(),
        }
    }

    pub fn add_price(&mut self, price: PriceTag) -> DomainResult<()> {
        if price.currency != self.currency {
            return Err(DomainError::CurrencyMismatch {
                left: format!("{:?}", self.currency),
                right: format!("{:?}", price.currency),
            });
        }
        // Validate
        PriceTag::new(
            price.currency,
            price.amount,
            price.customer_group.clone(),
            price.min_qty,
            price.valid_from,
            price.valid_until,
        )?;
        self.prices.push(price);
        Ok(())
    }

    pub fn prices(&self) -> &[PriceTag] {
        &self.prices
    }

    /// Resolve the best price at `at` for `customer_group` and `qty`.
    ///
    /// Deterministic resolution order:
    /// 1. Customer-group-specific, valid at `at`, min_qty <= qty, highest min_qty wins; tie: latest valid_from
    /// 2. General (no group), same rules
    /// 3. Error if nothing matches
    pub fn resolve(
        &self,
        at: Timestamp,
        customer_group: Option<&str>,
        qty: u32,
    ) -> DomainResult<Money> {
        if let Some(p) = self.best_match(at, customer_group, qty) {
            return Ok(p.amount);
        }
        if customer_group.is_some() {
            if let Some(p) = self.best_match(at, None, qty) {
                return Ok(p.amount);
            }
        }
        Err(DomainError::not_found(
            "Price",
            format!(
                "currency={:?} group={:?} at={} qty={}",
                self.currency,
                customer_group.unwrap_or("<none>"),
                at.0,
                qty
            ),
        ))
    }

    fn best_match(&self, at: Timestamp, group: Option<&str>, qty: u32) -> Option<&PriceTag> {
        let mut best: Option<&PriceTag> = None;
        for p in &self.prices {
            if !p.is_valid_at(at) {
                continue;
            }
            if !p.matches_group(group) {
                continue;
            }
            if p.min_qty > qty {
                continue;
            }
            best = Some(match best {
                None => p,
                Some(b) => {
                    if p.min_qty > b.min_qty {
                        p
                    } else if p.min_qty == b.min_qty && p.valid_from > b.valid_from {
                        p
                    } else {
                        b
                    }
                }
            });
        }
        best
    }
}
