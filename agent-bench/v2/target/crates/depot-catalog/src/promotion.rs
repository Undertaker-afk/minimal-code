//! Promotion rules and application against cart-like line items.

use crate::{Currency, DomainError, DomainResult, Money, Sku, Timestamp};

/// A line item in a cart, on which promotions are applied.
#[derive(Debug, Clone)]
pub struct CartLine {
    pub sku: Sku,
    pub quantity: u32,
    pub unit_price: Money,
}

impl CartLine {
    pub fn new(sku: Sku, quantity: u32, unit_price: Money) -> DomainResult<Self> {
        if quantity == 0 {
            return Err(DomainError::invalid("quantity", "must be > 0"));
        }
        if unit_price.is_negative() {
            return Err(DomainError::invalid("unit_price", "must be non-negative"));
        }
        Ok(CartLine {
            sku,
            quantity,
            unit_price,
        })
    }

    pub fn subtotal(&self) -> Money {
        self.unit_price.times(self.quantity as i64)
    }
}

/// A promotion rule type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromotionType {
    /// Percentage discount: `value_bps` basis points off (1000 = 10%).
    Percentage { bps: u32 },
    /// Fixed amount discount off the cart subtotal.
    FixedAmount { amount: Money },
    /// Buy X get Y free (cheapest of qualifying units free, simplified: Y free per X+Y group).
    BuyXGetY { buy: u32, get: u32 },
}

/// What the promotion applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplicableOn {
    EntireOrder,
    SpecificSkus(Vec<Sku>),
}

/// Stacking behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stacking {
    Allow,
    Exclusive,
}

/// A promotion rule.
#[derive(Debug, Clone)]
pub struct Promotion {
    pub id: String,
    pub name: String,
    pub promo_type: PromotionType,
    pub min_subtotal: Option<Money>,
    pub applicable_on: ApplicableOn,
    pub stacking: Stacking,
    pub valid_from: Timestamp,
    pub valid_until: Option<Timestamp>,
}

impl Promotion {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        promo_type: PromotionType,
        min_subtotal: Option<Money>,
        applicable_on: ApplicableOn,
        stacking: Stacking,
        valid_from: Timestamp,
        valid_until: Option<Timestamp>,
    ) -> DomainResult<Self> {
        let id = id.into();
        let name = name.into();
        if id.trim().is_empty() {
            return Err(DomainError::invalid("id", "must not be empty"));
        }
        if name.trim().is_empty() {
            return Err(DomainError::invalid("name", "must not be empty"));
        }
        match promo_type {
            PromotionType::Percentage { bps } => {
                if bps == 0 || bps > 10_000 {
                    return Err(DomainError::invalid("bps", "must be in 1..=10000"));
                }
            }
            PromotionType::FixedAmount { amount } => {
                if amount.is_negative() || amount.is_zero() {
                    return Err(DomainError::invalid("amount", "must be positive"));
                }
            }
            PromotionType::BuyXGetY { buy, get } => {
                if buy == 0 || get == 0 {
                    return Err(DomainError::invalid("buy_x_get_y", "buy and get must be > 0"));
                }
            }
        }
        if let Some(min) = min_subtotal {
            if min.is_negative() {
                return Err(DomainError::invalid("min_subtotal", "must be non-negative"));
            }
        }
        if let Some(until) = valid_until {
            if until < valid_from {
                return Err(DomainError::invalid("validity", "valid_until must be >= valid_from"));
            }
        }
        Ok(Promotion {
            id,
            name,
            promo_type,
            min_subtotal,
            applicable_on,
            stacking,
            valid_from,
            valid_until,
        })
    }

    pub fn is_valid_at(&self, at: Timestamp) -> bool {
        at >= self.valid_from && self.valid_until.map_or(true, |u| at <= u)
    }

    fn applies_to_sku(&self, sku: &Sku) -> bool {
        match &self.applicable_on {
            ApplicableOn::EntireOrder => true,
            ApplicableOn::SpecificSkus(skus) => skus.iter().any(|s| s == sku),
        }
    }
}

/// The result of applying a promotion.
#[derive(Debug, Clone)]
pub struct PromotionApplication {
    pub promotion_id: String,
    pub discount: Money,
}

/// Engine that evaluates and applies promotions against a cart.
pub struct PromotionEngine;

impl PromotionEngine {
    pub fn evaluate(
        promotions: &[Promotion],
        cart: &[CartLine],
        now: Timestamp,
    ) -> DomainResult<Vec<PromotionApplication>> {
        if cart.is_empty() {
            return Ok(Vec::new());
        }
        let currency = cart[0].unit_price.currency;
        for line in cart {
            if line.unit_price.currency != currency {
                return Err(DomainError::CurrencyMismatch {
                    left: format!("{:?}", currency),
                    right: format!("{:?}", line.unit_price.currency),
                });
            }
        }

        let cart_subtotal = cart
            .iter()
            .try_fold(Money::zero(currency), |acc, l| acc.checked_add(l.subtotal()))?;

        let mut applications: Vec<PromotionApplication> = Vec::new();
        let mut has_exclusive = false;
        let mut running_discount = Money::zero(currency);

        for promo in promotions {
            if !promo.is_valid_at(now) {
                continue;
            }
            if let Some(min) = promo.min_subtotal {
                if min.currency != currency {
                    continue;
                }
                if cart_subtotal.minor <= min.minor {
                    continue;
                }
            }

            let discount = Self::compute_discount(promo, cart, currency)?;
            if discount.is_zero() {
                continue;
            }

            if promo.stacking == Stacking::Exclusive {
                if has_exclusive {
                    if let Some(existing) = applications.first() {
                        if discount.minor > existing.discount.minor {
                            applications.clear();
                            applications.push(PromotionApplication {
                                promotion_id: promo.id.clone(),
                                discount,
                            });
                            running_discount = discount;
                        }
                    }
                } else {
                    applications.clear();
                    applications.push(PromotionApplication {
                        promotion_id: promo.id.clone(),
                        discount,
                    });
                    running_discount = discount;
                    has_exclusive = true;
                }
            } else if !has_exclusive {
                let next_total = running_discount.checked_add(discount)?;
                if next_total.minor > cart_subtotal.minor {
                    continue;
                }
                running_discount = next_total;
                applications.push(PromotionApplication {
                    promotion_id: promo.id.clone(),
                    discount,
                });
            }
        }

        Ok(applications)
    }

    fn compute_discount(
        promo: &Promotion,
        cart: &[CartLine],
        currency: Currency,
    ) -> DomainResult<Money> {
        match promo.promo_type {
            PromotionType::Percentage { bps } => {
                let eligible = eligible_subtotal(promo, cart, currency)?;
                let discount_minor = (eligible.minor as i128 * bps as i128 / 10_000i128) as i64;
                Ok(Money::new(discount_minor.max(0), currency))
            }
            PromotionType::FixedAmount { amount } => {
                if amount.currency != currency {
                    return Ok(Money::zero(currency));
                }
                let eligible = eligible_subtotal(promo, cart, currency)?;
                Ok(Money::new(amount.minor.min(eligible.minor).max(0), currency))
            }
            PromotionType::BuyXGetY { buy, get } => {
                let mut discount = Money::zero(currency);
                for line in cart {
                    if !promo.applies_to_sku(&line.sku) {
                        continue;
                    }
                    let group = buy + get;
                    if group == 0 {
                        continue;
                    }
                    let free_units = (line.quantity / group) * get;
                    if free_units > 0 {
                        discount = discount.checked_add(line.unit_price.times(free_units as i64))?;
                    }
                }
                Ok(discount)
            }
        }
    }
}

fn eligible_subtotal(promo: &Promotion, cart: &[CartLine], currency: Currency) -> DomainResult<Money> {
    let mut total = Money::zero(currency);
    for line in cart {
        if promo.applies_to_sku(&line.sku) {
            total = total.checked_add(line.subtotal())?;
        }
    }
    Ok(total)
}
