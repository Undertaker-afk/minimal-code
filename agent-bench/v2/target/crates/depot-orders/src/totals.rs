//! Order totals computation: subtotals, line/order discounts, tax by category,
//! and rounding rules.
//!
//! Tax is applied per-line by category using basis-point rates supplied by the
//! caller. Order-level discount is distributed proportionally across taxable
//! line nets using the "proportional by net" method to keep line-level tax
//! auditable; rounding remainder is assigned to the largest-share line.

use std::collections::BTreeMap;

use depot_core::{Currency, DomainError, DomainResult, Money};

use crate::model::{Order, OrderLine, TaxCategory};

/// Tax rates in basis points by category.
pub type TaxTable = BTreeMap<TaxCategory, i64>;

/// Look up a tax rate in bps for a category. Missing categories default to 0.
/// Negative rates are rejected by `validate_tax_table`.
pub fn tax_bps(table: &TaxTable, category: TaxCategory) -> i64 {
    table.get(&category).copied().unwrap_or(0)
}

/// Validate a tax table: rates must be 0..=100_000 (up to 1000%, generous ceiling
/// for edge jurisdictions; typical VAT is 0-3000 bps).
pub fn validate_tax_table(table: &TaxTable) -> DomainResult<()> {
    for (cat, bps) in table {
        if !(-0..=100_000).contains(bps) {
            return Err(DomainError::invalid(
                "tax_table",
                format!("rate for {cat} out of range: {bps}"),
            ));
        }
        if *bps < 0 {
            return Err(DomainError::invalid(
                "tax_table",
                format!("rate for {cat} must not be negative: {bps}"),
            ));
        }
    }
    Ok(())
}

/// Computed totals for a single line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineTotals {
    pub line_id: String,
    pub sku: String,
    pub quantity: i64,
    pub gross: Money,
    pub line_discount: Money,
    pub net_before_order_discount: Money,
    /// Order-level discount share allocated to this line.
    pub order_discount_share: Money,
    /// Net after all discounts, before tax.
    pub taxable_amount: Money,
    pub tax_category: TaxCategory,
    pub tax_bps: i64,
    pub tax_amount: Money,
    /// Final line total including tax.
    pub total: Money,
}

/// Computed totals for an entire order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderTotals {
    pub currency: Currency,
    pub line_count: usize,
    pub total_quantity: i64,
    pub gross_subtotal: Money,
    pub line_discount_total: Money,
    pub net_before_order_discount: Money,
    pub order_discount_bps: i64,
    pub order_discount_total: Money,
    pub taxable_amount: Money,
    pub tax_total: Money,
    pub grand_total: Money,
    pub lines: Vec<LineTotals>,
}

impl OrderTotals {
    /// Per-category tax breakdown: (category, taxable_amount, tax_amount).
    pub fn tax_breakdown(&self) -> Vec<(TaxCategory, Money, Money)> {
        let mut by_cat: BTreeMap<TaxCategory, (i64, i64)> = BTreeMap::new();
        for lt in &self.lines {
            let entry = by_cat.entry(lt.tax_category).or_insert((0, 0));
            entry.0 += lt.taxable_amount.minor;
            entry.1 += lt.tax_amount.minor;
        }
        by_cat
            .into_iter()
            .map(|(cat, (taxable, tax))| {
                (
                    cat,
                    Money::new(taxable, self.currency),
                    Money::new(tax, self.currency),
                )
            })
            .collect()
    }

    /// Effective tax rate in bps over taxable amount (0 if taxable is zero).
    pub fn effective_tax_bps(&self) -> i64 {
        if self.taxable_amount.minor == 0 {
            return 0;
        }
        let raw = self.tax_total.minor as i128 * 10_000i128 / self.taxable_amount.minor as i128;
        raw as i64
    }
}

/// Compute totals for an order using the provided tax table.
///
/// Rounding rules:
/// - Line discount is `gross.apply_bps(line_discount_bps)`.
/// - Order discount is computed as `net_before_order_discount.apply_bps(order_discount_bps)`
///   for the headline total, then distributed proportionally across line nets
///   by integer minor-units. Any rounding remainder from proportional distribution
///   is applied to the line with the largest net share (first among ties) so
///   that sum(line.order_discount_share) == order_discount_total.
/// - Tax is computed per line on `taxable_amount = net_before_order_discount - order_discount_share`
///   using `apply_bps(tax_bps)`.
pub fn compute_totals(order: &Order, tax_table: &TaxTable) -> DomainResult<OrderTotals> {
    order.validate()?;
    validate_tax_table(tax_table)?;
    if !(0..=10_000).contains(&order.order_discount_bps) {
        return Err(DomainError::invalid(
            "order.order_discount_bps",
            "must be 0..=10000",
        ));
    }

    let currency = order.currency;
    let mut line_nets: Vec<(usize, i64)> = Vec::with_capacity(order.lines.len());
    let mut gross_subtotal = 0i64;
    let mut line_discount_total = 0i64;
    let mut net_before_order_discount = 0i64;

    for (idx, line) in order.lines.iter().enumerate() {
        let gross = line.gross().minor;
        let line_disc = line.discount_amount().minor;
        let net = gross - line_disc;
        gross_subtotal += gross;
        line_discount_total += line_disc;
        net_before_order_discount += net;
        line_nets.push((idx, net));
    }

    let order_discount_total_minor = Money::new(net_before_order_discount, currency)
        .apply_bps(order.order_discount_bps)
        .minor
        .max(0)
        .min(net_before_order_discount.max(0));

    let shares = distribute_proportionally(net_before_order_discount, order_discount_total_minor, &line_nets);

    let mut lines_out = Vec::with_capacity(order.lines.len());
    let mut taxable_amount_total = 0i64;
    let mut tax_total = 0i64;
    let mut grand_total = 0i64;
    let mut total_quantity = 0i64;

    for (idx, line) in order.lines.iter().enumerate() {
        let gross = line.gross();
        let line_discount = line.discount_amount();
        let net_before = Money::new(line_nets[idx].1, currency);
        let share = Money::new(shares[idx], currency);
        let taxable_minor = (net_before.minor - share.minor).max(0);
        let taxable = Money::new(taxable_minor, currency);
        let rate = tax_bps(tax_table, line.tax_category);
        let tax = taxable.apply_bps(rate);
        let total = Money::new(taxable.minor + tax.minor, currency);

        taxable_amount_total += taxable.minor;
        tax_total += tax.minor;
        grand_total += total.minor;
        total_quantity += line.quantity;

        lines_out.push(LineTotals {
            line_id: line.line_id.clone(),
            sku: line.sku.to_string(),
            quantity: line.quantity,
            gross,
            line_discount,
            net_before_order_discount: net_before,
            order_discount_share: share,
            taxable_amount: taxable,
            tax_category: line.tax_category,
            tax_bps: rate,
            tax_amount: tax,
            total,
        });
    }

    Ok(OrderTotals {
        currency,
        line_count: order.lines.len(),
        total_quantity,
        gross_subtotal: Money::new(gross_subtotal, currency),
        line_discount_total: Money::new(line_discount_total, currency),
        net_before_order_discount: Money::new(net_before_order_discount, currency),
        order_discount_bps: order.order_discount_bps,
        order_discount_total: Money::new(order_discount_total_minor, currency),
        taxable_amount: Money::new(taxable_amount_total, currency),
        tax_total: Money::new(tax_total, currency),
        grand_total: Money::new(grand_total, currency),
        lines: lines_out,
    })
}

/// Distribute `discount_total` proportionally across lines by net amount.
/// Returns a vec of shares indexed the same as `line_nets` input order (by idx).
fn distribute_proportionally(total_net: i64, discount_total: i64, line_nets: &[(usize, i64)]) -> Vec<i64> {
    let n = line_nets.len();
    let mut shares = vec![0i64; n];
    if n == 0 || discount_total <= 0 || total_net <= 0 {
        return shares;
    }

    // Compute floor shares and track fractional remainders for largest-remainder method.
    let mut allocated = 0i64;
    let mut remainders: Vec<(usize, i128)> = Vec::with_capacity(n);
    let mut max_net_idx: usize = 0;
    let mut max_net_val: i64 = i64::MIN;

    for (i, (_orig_idx, net)) in line_nets.iter().enumerate() {
        let net_clamped = (*net).max(0) as i128;
        let raw = net_clamped * discount_total as i128;
        let floor_share = (raw / total_net as i128) as i64;
        let rem = raw % total_net as i128;
        shares[i] = floor_share;
        allocated += floor_share;
        remainders.push((i, rem));
        if *net > max_net_val {
            max_net_val = *net;
            max_net_idx = i;
        }
    }

    // Distribute leftover by largest remainder; stable tie-break by original index.
    let mut leftover = discount_total - allocated;
    if leftover > 0 {
        remainders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (i, _) in remainders {
            if leftover == 0 {
                break;
            }
            // Don't allocate more discount than the line net.
            let net = line_nets[i].1.max(0);
            if shares[i] < net {
                shares[i] += 1;
                leftover -= 1;
            }
        }
    }

    // If still leftover (e.g. all nets zero except rounding oddity), dump on max net line.
    if leftover > 0 && n > 0 {
        let net = line_nets[max_net_idx].1.max(0);
        let can_take = (net - shares[max_net_idx]).max(0);
        let take = leftover.min(can_take);
        shares[max_net_idx] += take;
    }

    shares
}

/// Convenience: compute totals for a set of order lines as if they were a standalone
/// order with the given currency and order-level discount. Useful for quotes/carts.
pub fn compute_line_totals(
    currency: Currency,
    lines: &[OrderLine],
    order_discount_bps: i64,
    tax_table: &TaxTable,
) -> DomainResult<OrderTotals> {
    // Build a synthetic order shell for validation and reuse.
    // We construct a minimal valid order using dummy IDs and addresses.
    use depot_core::{CustomerId, OrderId, Timestamp};
    use crate::model::{CustomerAddress, Order};

    let dummy_addr = CustomerAddress::new(
        "Quote",
        "N/A",
        None,
        "N/A",
        None,
        "00000",
        "US",
    )?;
    let mut order = Order::new(
        OrderId::new("QUOTE-000000"),
        CustomerId::new("CUST-000000"),
        currency,
        dummy_addr.clone(),
        dummy_addr,
        Timestamp::from_millis(0),
    )?;
    order.set_order_discount_bps(order_discount_bps)?;
    for l in lines {
        order.add_line(l.clone())?;
    }
    compute_totals(&order, tax_table)
}