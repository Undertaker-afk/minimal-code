//! Order search/filter: by status, customer, date range, totals; sorting; Page.
//!
//! The `Page` and `PageRequest` types from `depot-core` are used for pagination.

use std::cmp::Ordering;
use std::fmt;

use depot_core::{DomainError, DomainResult, Money, Page, PageRequest, Timestamp};

use crate::model::Order;
use crate::state::OrderState;
use crate::totals::{compute_totals, OrderTotals, TaxTable};

/// Sort specification for order search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderSearchSort {
    CreatedAsc,
    CreatedDesc,
    TotalAsc,
    TotalDesc,
    LineCountAsc,
    LineCountDesc,
    IdAsc,
    IdDesc,
}

impl OrderSearchSort {
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "created-asc" | "created_asc" => Ok(OrderSearchSort::CreatedAsc),
            "created-desc" | "created_desc" => Ok(OrderSearchSort::CreatedDesc),
            "total-asc" | "total_asc" => Ok(OrderSearchSort::TotalAsc),
            "total-desc" | "total_desc" => Ok(OrderSearchSort::TotalDesc),
            "linecount-asc" | "line_count_asc" | "linecount_asc" => Ok(OrderSearchSort::LineCountAsc),
            "linecount-desc" | "line_count_desc" | "linecount_desc" => {
                Ok(OrderSearchSort::LineCountDesc)
            }
            "id-asc" | "id_asc" => Ok(OrderSearchSort::IdAsc),
            "id-desc" | "id_desc" => Ok(OrderSearchSort::IdDesc),
            other => Err(DomainError::invalid(
                "order_search_sort",
                format!("unknown sort field {other:?}"),
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            OrderSearchSort::CreatedAsc => "created-asc",
            OrderSearchSort::CreatedDesc => "created-desc",
            OrderSearchSort::TotalAsc => "total-asc",
            OrderSearchSort::TotalDesc => "total-desc",
            OrderSearchSort::LineCountAsc => "linecount-asc",
            OrderSearchSort::LineCountDesc => "linecount-desc",
            OrderSearchSort::IdAsc => "id-asc",
            OrderSearchSort::IdDesc => "id-desc",
        }
    }
}

impl fmt::Display for OrderSearchSort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single search hit with computed totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderSearchResult {
    pub id: String,
    pub customer_id: String,
    pub state: OrderState,
    pub created_at: Timestamp,
    pub grand_total: Money,
    pub line_count: usize,
    pub total_quantity: i64,
}

impl OrderSearchResult {
    pub fn from_order(order: &Order, totals: &OrderTotals) -> Self {
        Self {
            id: order.id.to_string(),
            customer_id: order.customer_id.to_string(),
            state: order.state,
            created_at: order.created_at,
            grand_total: totals.grand_total,
            line_count: totals.line_count,
            total_quantity: totals.total_quantity,
        }
    }
}

/// Search criteria for filtering and sorting orders.
#[derive(Debug, Clone)]
pub struct OrderSearch {
    /// Status filter; matches orders in any of the listed states. Empty means all.
    pub statuses: Vec<OrderState>,
    /// Customer ID filter; exact match.
    pub customer_id: Option<String>,
    /// Inclusive created_at range [start, end].
    pub date_range: Option<(Timestamp, Timestamp)>,
    /// Minimum grand total in minor units.
    pub minimum_total_minor: Option<i64>,
    /// Maximum grand total in minor units.
    pub maximum_total_minor: Option<i64>,
    /// Sort field.
    pub sort: OrderSearchSort,
}

impl Default for OrderSearch {
    fn default() -> Self {
        Self {
            statuses: Vec::new(),
            customer_id: None,
            date_range: None,
            minimum_total_minor: None,
            maximum_total_minor: None,
            sort: OrderSearchSort::CreatedDesc,
        }
    }
}

impl OrderSearch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_status(mut self, status: OrderState) -> Self {
        if !self.statuses.iter().any(|s| *s == status) {
            self.statuses.push(status);
        }
        self
    }

    pub fn with_statuses(mut self, statuses: impl IntoIterator<Item = OrderState>) -> Self {
        for s in statuses {
            if !self.statuses.iter().any(|x| *x == s) {
                self.statuses.push(s);
            }
        }
        self
    }

    pub fn with_customer(mut self, customer_id: impl Into<String>) -> Self {
        self.customer_id = Some(customer_id.into());
        self
    }

    pub fn with_date_range(mut self, start: Timestamp, end: Timestamp) -> Self {
        self.date_range = Some((start, end));
        self
    }

    pub fn with_min_total(mut self, minor: i64) -> Self {
        self.minimum_total_minor = Some(minor);
        self
    }

    pub fn with_max_total(mut self, minor: i64) -> Self {
        self.maximum_total_minor = Some(minor);
        self
    }

    pub fn with_sort(mut self, sort: OrderSearchSort) -> Self {
        self.sort = sort;
        self
    }

    /// Match an order against non-total criteria. Total criteria require computed totals.
    pub fn matches_non_total(&self, order: &Order) -> bool {
        if !self.statuses.is_empty() && !self.statuses.iter().any(|s| *s == order.state) {
            return false;
        }
        if let Some(cid) = &self.customer_id {
            if order.customer_id.as_str() != cid {
                return false;
            }
        }
        if let Some((start, end)) = &self.date_range {
            if order.created_at < *start || order.created_at > *end {
                return false;
            }
        }
        true
    }

    fn matches_totals(&self, totals: &OrderTotals) -> bool {
        if let Some(min) = self.minimum_total_minor {
            if totals.grand_total.minor < min {
                return false;
            }
        }
        if let Some(max) = self.maximum_total_minor {
            if totals.grand_total.minor > max {
                return false;
            }
        }
        true
    }

    /// Run the search over `orders`, computing totals with `tax_table`.
    /// Returns all matching results in sort order (unpaginated).
    pub fn find_all(
        &self,
        orders: &[Order],
        tax_table: &TaxTable,
    ) -> DomainResult<Vec<OrderSearchResult>> {
        let mut matched = Vec::new();
        for order in orders {
            if !self.matches_non_total(order) {
                continue;
            }
            let totals = compute_totals(order, tax_table)?;
            if !self.matches_totals(&totals) {
                continue;
            }
            matched.push(OrderSearchResult::from_order(order, &totals));
        }
        sort_results(&mut matched, self.sort);
        Ok(matched)
    }

    /// Run the search and return a paginated result.
    pub fn find_page(
        &self,
        orders: &[Order],
        tax_table: &TaxTable,
        req: PageRequest,
    ) -> DomainResult<Page<OrderSearchResult>> {
        let matched = self.find_all(orders, tax_table)?;
        Ok(Page::from_vec(matched, req))
    }

    /// Count matching orders without materializing a full result page.
    pub fn count(&self, orders: &[Order], tax_table: &TaxTable) -> DomainResult<usize> {
        let mut count = 0usize;
        for order in orders {
            if !self.matches_non_total(order) {
                continue;
            }
            let totals = compute_totals(order, tax_table)?;
            if self.matches_totals(&totals) {
                count += 1;
            }
        }
        Ok(count)
    }
}

/// Legacy-style alias used by some callers; same as `OrderSearchResult`.
pub type PageOrderSearch = OrderSearchResult;

fn sort_results(results: &mut [OrderSearchResult], sort: OrderSearchSort) {
    results.sort_by(|a, b| {
        let ord = match sort {
            OrderSearchSort::CreatedAsc => a
                .created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id)),
            OrderSearchSort::CreatedDesc => b
                .created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id)),
            OrderSearchSort::TotalAsc => a
                .grand_total
                .minor
                .cmp(&b.grand_total.minor)
                .then_with(|| a.id.cmp(&b.id)),
            OrderSearchSort::TotalDesc => b
                .grand_total
                .minor
                .cmp(&a.grand_total.minor)
                .then_with(|| a.id.cmp(&b.id)),
            OrderSearchSort::LineCountAsc => a
                .line_count
                .cmp(&b.line_count)
                .then_with(|| a.id.cmp(&b.id)),
            OrderSearchSort::LineCountDesc => b
                .line_count
                .cmp(&a.line_count)
                .then_with(|| a.id.cmp(&b.id)),
            OrderSearchSort::IdAsc => a.id.cmp(&b.id),
            OrderSearchSort::IdDesc => b.id.cmp(&a.id),
        };
        if ord == Ordering::Equal {
            a.id.cmp(&b.id)
        } else {
            ord
        }
    });
}