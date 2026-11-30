//! ## `search` module
//!
//! Lightweight tokenizer, in-memory inverted index, filters by category/price/attribute,
//! sorting, and paged results via [`depot_core::Page`].
//!
//! The index is an in-memory snapshot: callers add/remove products explicitly. Search
//! operates on indexed products and applies filters in a deterministic order:
//! text match (AND of tokens) -> status Active -> category -> price range -> attribute.
//! Relevance scoring rewards name matches over description matches.

use crate::category::CategoryId;
use crate::product::{AttributeValue, Product, ProductStatus};
use crate::{Page, PageRequest};
use std::collections::{HashMap, HashSet};

/// Search query combining full-text, structured filters, sort, and pagination.
#[derive(Debug, Clone)]
pub struct SearchQuery {
    /// Free-text query; tokens are ANDed.
    pub text: Option<String>,
    /// Restrict to products assigned to this category.
    pub category_id: Option<CategoryId>,
    /// Minimum unit price in minor units (inclusive), when price metadata is present.
    pub min_price_minor: Option<i64>,
    /// Maximum unit price in minor units (inclusive), when price metadata is present.
    pub max_price_minor: Option<i64>,
    /// Attribute key to filter on (requires `attribute_value`).
    pub attribute_key: Option<String>,
    /// Attribute value to match (stringified comparison).
    pub attribute_value: Option<String>,
    /// Sort order for the result set.
    pub sort: SearchSort,
    /// Pagination parameters.
    pub page: PageRequest,
}

impl Default for SearchQuery {
    fn default() -> Self {
        SearchQuery {
            text: None,
            category_id: None,
            min_price_minor: None,
            max_price_minor: None,
            attribute_key: None,
            attribute_value: None,
            sort: SearchSort::Relevance,
            page: PageRequest::new(1, 20),
        }
    }
}

impl SearchQuery {
    /// Create a query with default filters and the given text.
    pub fn with_text(text: impl Into<String>) -> Self {
        let mut q = Self::default();
        let t = text.into();
        if !t.trim().is_empty() {
            q.text = Some(t);
        }
        q
    }

    /// Set the category filter.
    pub fn in_category(mut self, category_id: CategoryId) -> Self {
        self.category_id = Some(category_id);
        self
    }

    /// Set an inclusive price range filter (minor units).
    pub fn with_price_range(mut self, min: Option<i64>, max: Option<i64>) -> Self {
        self.min_price_minor = min;
        self.max_price_minor = max;
        self
    }

    /// Set an attribute equality filter.
    pub fn with_attribute(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.attribute_key = Some(key.into());
        self.attribute_value = Some(value.into());
        self
    }

    /// Set sort order.
    pub fn sort_by(mut self, sort: SearchSort) -> Self {
        self.sort = sort;
        self
    }

    /// Set pagination.
    pub fn with_page(mut self, page: PageRequest) -> Self {
        self.page = page;
        self
    }
}

/// Sort order for search results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchSort {
    /// Best text match first; ties broken by name ascending.
    Relevance,
    /// Name ascending (lexicographic).
    NameAsc,
    /// Name descending.
    NameDesc,
    /// Newest first by `created_at`.
    Newest,
    /// Oldest first by `created_at`.
    Oldest,
    /// Lowest indexed price first; products without price sort last.
    PriceAsc,
    /// Highest indexed price first; products without price sort last.
    PriceDesc,
}

/// A structured filter set that can be applied independently of free text.
/// Useful for browse/category pages.
#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    pub category_id: Option<CategoryId>,
    pub min_price_minor: Option<i64>,
    pub max_price_minor: Option<i64>,
    pub attribute_key: Option<String>,
    pub attribute_value: Option<String>,
}

impl SearchFilter {
    pub fn matches(&self, product: &Product, price_minor: Option<i64>) -> bool {
        if let Some(cat) = self.category_id {
            if !product.category_ids.contains(&cat) {
                return false;
            }
        }
        if let Some(min) = self.min_price_minor {
            match price_minor {
                Some(p) if p >= min => {}
                _ => return false,
            }
        }
        if let Some(max) = self.max_price_minor {
            match price_minor {
                Some(p) if p <= max => {}
                _ => return false,
            }
        }
        if let (Some(k), Some(v)) = (&self.attribute_key, &self.attribute_value) {
            if !attribute_matches(product, k, v) {
                return false;
            }
        }
        true
    }
}

/// A single search hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub product_id: String,
    pub sku: String,
    pub name: String,
    pub score: i64,
    pub price_minor: Option<i64>,
}

/// Snapshot of index statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexStats {
    pub product_count: usize,
    pub token_count: usize,
    pub active_count: usize,
}

#[derive(Debug, Clone)]
struct IndexedProduct {
    product: Product,
    /// Optional indexed unit price in minor units for filtering/sorting.
    price_minor: Option<i64>,
    /// Precomputed name tokens for scoring.
    name_tokens: Vec<String>,
    /// Precomputed description tokens for scoring.
    desc_tokens: Vec<String>,
}

/// In-memory inverted index over products.
pub struct CatalogIndex {
    inverted: HashMap<String, HashSet<usize>>,
    entries: Vec<IndexedProduct>,
    // product_id string -> index in entries for fast updates/removals
    id_pos: HashMap<String, usize>,
}

impl CatalogIndex {
    /// Create an empty index.
    pub fn new() -> Self {
        CatalogIndex {
            inverted: HashMap::new(),
            entries: Vec::new(),
            id_pos: HashMap::new(),
        }
    }

    /// Add or replace a product in the index. If the product id already exists,
    /// the old entry is removed and replaced (index rebuilt for correctness).
    pub fn add_product(&mut self, product: Product) {
        self.add_product_with_price(product, None);
    }

    /// Add or replace a product with an optional indexed price (minor units).
    pub fn add_product_with_price(&mut self, product: Product, price_minor: Option<i64>) {
        let pid = product.id.to_string();
        if self.id_pos.contains_key(&pid) {
            self.remove_product(&pid);
        }
        let idx = self.entries.len();
        let name_tokens = tokenize(&product.name);
        let desc_tokens = product
            .description
            .as_deref()
            .map(tokenize)
            .unwrap_or_default();
        for token in name_tokens.iter().chain(desc_tokens.iter()) {
            self.inverted.entry(token.clone()).or_default().insert(idx);
        }
        self.id_pos.insert(pid, idx);
        self.entries.push(IndexedProduct {
            product,
            price_minor,
            name_tokens,
            desc_tokens,
        });
    }

    /// Update the indexed price for an existing product. Returns false if not found.
    pub fn set_price(&mut self, product_id: &str, price_minor: Option<i64>) -> bool {
        if let Some(&idx) = self.id_pos.get(product_id) {
            if let Some(entry) = self.entries.get_mut(idx) {
                entry.price_minor = price_minor;
                return true;
            }
        }
        false
    }

    /// Remove a product by its id string. Returns true if removed.
    pub fn remove_product(&mut self, product_id: &str) -> bool {
        let Some(&idx) = self.id_pos.get(product_id) else {
            return false;
        };
        // Remove token references for this entry
        let entry = &self.entries[idx];
        for token in entry.name_tokens.iter().chain(entry.desc_tokens.iter()) {
            if let Some(set) = self.inverted.get_mut(token) {
                set.remove(&idx);
                if set.is_empty() {
                    self.inverted.remove(token);
                }
            }
        }
        self.entries.remove(idx);
        self.id_pos.remove(product_id);
        self.rebuild_positions_and_tokens();
        true
    }

    fn rebuild_positions_and_tokens(&mut self) {
        self.inverted.clear();
        self.id_pos.clear();
        for (idx, entry) in self.entries.iter().enumerate() {
            self.id_pos.insert(entry.product.id.to_string(), idx);
            for token in entry.name_tokens.iter().chain(entry.desc_tokens.iter()) {
                self.inverted.entry(token.clone()).or_default().insert(idx);
            }
        }
    }

    /// Search the index. Only `Active` products are returned.
    pub fn search(&self, query: &SearchQuery) -> Page<SearchResult> {
        let candidates = self.candidate_indices(query.text.as_deref());

        let mut scored: Vec<(i64, &IndexedProduct)> = Vec::new();
        for idx in candidates {
            let Some(entry) = self.entries.get(idx) else {
                continue;
            };
            let p = &entry.product;
            if p.status != ProductStatus::Active {
                continue;
            }
            if let Some(cat) = query.category_id {
                if !p.category_ids.contains(&cat) {
                    continue;
                }
            }
            if !price_in_range(entry.price_minor, query.min_price_minor, query.max_price_minor) {
                continue;
            }
            if let (Some(k), Some(v)) = (&query.attribute_key, &query.attribute_value) {
                if !attribute_matches(p, k, v) {
                    continue;
                }
            }

            let score = compute_score(query.text.as_deref(), entry);
            scored.push((score, entry));
        }

        sort_results(&mut scored, query.sort);

        let total = scored.len();
        let items = scored
            .into_iter()
            .skip(query.page.offset())
            .take(query.page.per_page)
            .map(|(score, entry)| SearchResult {
                product_id: entry.product.id.to_string(),
                sku: entry.product.sku.as_str().to_string(),
                name: entry.product.name.clone(),
                score,
                price_minor: entry.price_minor,
            })
            .collect();

        Page {
            items,
            page: query.page.page,
            per_page: query.page.per_page,
            total,
        }
    }

    /// Return products matching a filter, ignoring text/relevance.
    pub fn filter(&self, filter: &SearchFilter, page: PageRequest) -> Page<SearchResult> {
        let mut matches: Vec<&IndexedProduct> = self
            .entries
            .iter()
            .filter(|e| e.product.status == ProductStatus::Active)
            .filter(|e| filter.matches(&e.product, e.price_minor))
            .collect();
        matches.sort_by(|a, b| a.product.name.cmp(&b.product.name));
        let total = matches.len();
        let items = matches
            .into_iter()
            .skip(page.offset())
            .take(page.per_page)
            .map(|e| SearchResult {
                product_id: e.product.id.to_string(),
                sku: e.product.sku.as_str().to_string(),
                name: e.product.name.clone(),
                score: 0,
                price_minor: e.price_minor,
            })
            .collect();
        Page {
            items,
            page: page.page,
            per_page: page.per_page,
            total,
        }
    }

    fn candidate_indices(&self, text: Option<&str>) -> Vec<usize> {
        let Some(text) = text else {
            return (0..self.entries.len()).collect();
        };
        let tokens = tokenize(text);
        if tokens.is_empty() {
            return (0..self.entries.len()).collect();
        }

        let mut sets: Vec<&HashSet<usize>> = Vec::with_capacity(tokens.len());
        for token in &tokens {
            match self.inverted.get(token) {
                Some(set) => sets.push(set),
                None => return Vec::new(),
            }
        }
        // Start from smallest set for efficiency
        sets.sort_by_key(|s| s.len());
        let mut result: HashSet<usize> = sets[0].clone();
        for set in &sets[1..] {
            result.retain(|idx| set.contains(idx));
            if result.is_empty() {
                break;
            }
        }
        result.into_iter().collect()
    }

    /// Number of indexed products (all statuses).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Index statistics.
    pub fn stats(&self) -> IndexStats {
        let active_count = self
            .entries
            .iter()
            .filter(|e| e.product.status == ProductStatus::Active)
            .count();
        IndexStats {
            product_count: self.entries.len(),
            token_count: self.inverted.len(),
            active_count,
        }
    }

    /// Look up an indexed product by id.
    pub fn get(&self, product_id: &str) -> Option<&Product> {
        self.id_pos
            .get(product_id)
            .and_then(|&idx| self.entries.get(idx))
            .map(|e| &e.product)
    }

    /// Look up the indexed price (minor units) for a product.
    pub fn get_price(&self, product_id: &str) -> Option<i64> {
        self.id_pos
            .get(product_id)
            .and_then(|&idx| self.entries.get(idx))
            .and_then(|e| e.price_minor)
    }

    /// Return all indexed product ids in insertion order.
    pub fn product_ids(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.product.id.to_string()).collect()
    }
}

impl Default for CatalogIndex {
    fn default() -> Self {
        Self::new()
    }
}

fn tokenize(text: &str) -> Vec<String> {
    let mut tokens: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    tokens.dedup();
    tokens
}

fn price_in_range(price_minor: Option<i64>, min: Option<i64>, max: Option<i64>) -> bool {
    if min.is_none() && max.is_none() {
        return true;
    }
    let Some(p) = price_minor else {
        return false;
    };
    if let Some(min) = min {
        if p < min {
            return false;
        }
    }
    if let Some(max) = max {
        if p > max {
            return false;
        }
    }
    true
}

fn attribute_matches(product: &Product, key: &str, expected: &str) -> bool {
    let Some(val) = product.get_attribute(key) else {
        return false;
    };
    match val {
        AttributeValue::Str(s) => s.eq_ignore_ascii_case(expected),
        AttributeValue::I64(n) => expected.parse::<i64>().map(|e| *n == e).unwrap_or(false),
        AttributeValue::Bool(b) => {
            let e = expected.trim().to_ascii_lowercase();
            matches!((b, e.as_str()), (true, "true") | (false, "false"))
        }
    }
}

fn compute_score(text: Option<&str>, entry: &IndexedProduct) -> i64 {
    let Some(text) = text else {
        return 0;
    };
    let tokens = tokenize(text);
    if tokens.is_empty() {
        return 0;
    }
    let mut score: i64 = 0;
    let name_lower = entry.product.name.to_lowercase();
    let desc_lower = entry
        .product
        .description
        .as_deref()
        .unwrap_or("")
        .to_lowercase();

    for token in &tokens {
        if name_lower == *token {
            score += 50;
        } else if name_lower.starts_with(token) {
            score += 25;
        } else if name_lower.contains(token) {
            score += 10;
        }
        if desc_lower.contains(token) {
            score += 3;
        }
        // exact token presence in precomputed tokens
        if entry.name_tokens.iter().any(|t| t == token) {
            score += 5;
        }
        if entry.desc_tokens.iter().any(|t| t == token) {
            score += 1;
        }
    }
    score
}

fn sort_results(results: &mut [(i64, &IndexedProduct)], sort: SearchSort) {
    match sort {
        SearchSort::Relevance => {
            results.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.product.name.cmp(&b.1.product.name)));
        }
        SearchSort::NameAsc => {
            results.sort_by(|a, b| a.1.product.name.cmp(&b.1.product.name));
        }
        SearchSort::NameDesc => {
            results.sort_by(|a, b| b.1.product.name.cmp(&a.1.product.name));
        }
        SearchSort::Newest => {
            results.sort_by(|a, b| {
                b.1.product
                    .created_at
                    .cmp(&a.1.product.created_at)
                    .then_with(|| a.1.product.name.cmp(&b.1.product.name))
            });
        }
        SearchSort::Oldest => {
            results.sort_by(|a, b| {
                a.1.product
                    .created_at
                    .cmp(&b.1.product.created_at)
                    .then_with(|| a.1.product.name.cmp(&b.1.product.name))
            });
        }
        SearchSort::PriceAsc => {
            results.sort_by(|a, b| {
                let ap = a.1.price_minor.unwrap_or(i64::MAX);
                let bp = b.1.price_minor.unwrap_or(i64::MAX);
                ap.cmp(&bp).then_with(|| a.1.product.name.cmp(&b.1.product.name))
            });
        }
        SearchSort::PriceDesc => {
            results.sort_by(|a, b| {
                let ap = a.1.price_minor.unwrap_or(i64::MIN);
                let bp = b.1.price_minor.unwrap_or(i64::MIN);
                bp.cmp(&ap).then_with(|| a.1.product.name.cmp(&b.1.product.name))
            });
        }
    }
}
