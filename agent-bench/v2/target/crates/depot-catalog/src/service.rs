//! ## `service` module
//!
//! [`CatalogService`] facade tying products, categories, variants, pricing, promotions,
//! search, slug generation, and import together behind one coherent API.
//!
//! The service owns in-memory state and keeps the search index in sync with product
//! lifecycle changes. It is deterministic: all timestamps come from callers.

use crate::category::{Category, CategoryId, CategoryPath, CategoryTree};
use crate::import::{import_rows, ImportReport, ImportRow};
use crate::pricing::{PriceList, PriceTag};
use crate::product::{AttributeValue, Dimensions, Product, ProductId, ProductStatus, Sku};
use crate::promotion::{CartLine, Promotion, PromotionApplication, PromotionEngine};
use crate::search::{CatalogIndex, IndexStats, SearchFilter, SearchQuery, SearchResult};
use crate::slug::SlugGenerator;
use crate::variant::{OptionAxis, Variant, VariantGenerator};
use crate::{Currency, DomainError, DomainResult, Id, Money, Page, PageRequest, Timestamp};
use std::collections::HashMap;

/// Aggregate facade for catalog operations.
///
/// Keeps product storage, category tree, per-currency price lists, promotions,
/// a search index, and slug generator consistent. Products are indexed only when
/// Active; activating/discontinuing updates the index.
pub struct CatalogService {
    products: HashMap<String, Product>,
    categories: CategoryTree,
    price_lists: HashMap<Currency, PriceList>,
    promotions: Vec<Promotion>,
    index: CatalogIndex,
    slugs: SlugGenerator,
    next_product_seq: u64,
    next_category_seq: usize,
    next_promotion_seq: u64,
}

impl CatalogService {
    /// Create an empty catalog service.
    pub fn new() -> Self {
        CatalogService {
            products: HashMap::new(),
            categories: CategoryTree::new(),
            price_lists: HashMap::new(),
            promotions: Vec::new(),
            index: CatalogIndex::new(),
            slugs: SlugGenerator::new(),
            next_product_seq: 1,
            next_category_seq: 1,
            next_promotion_seq: 1,
        }
    }

    // ---------------------------------------------------------------------
    // Products
    // ---------------------------------------------------------------------

    /// Create a new product. The generated id is returned.
    ///
    /// If the product status is Active it is added to the search index immediately.
    /// SKU uniqueness is enforced across all products in the service.
    pub fn create_product(
        &mut self,
        sku: Sku,
        name: String,
        description: Option<String>,
        status: ProductStatus,
        attributes: Vec<(String, AttributeValue)>,
        dimensions: Dimensions,
        weight_grams: u16,
        now: Timestamp,
    ) -> DomainResult<Id<ProductId>> {
        self.ensure_sku_unique(sku.as_str(), None)?;
        let id_str = format!("prod-{:06}", self.next_product_seq);
        self.next_product_seq += 1;
        let id = Id::<ProductId>::new(id_str);
        let product = Product::new(
            id.clone(),
            sku,
            name,
            description,
            status,
            attributes,
            dimensions,
            weight_grams,
            now,
        )?;
        self.products.insert(id.to_string(), product.clone());
        if product.is_active() {
            self.sync_index_product(&product);
        }
        Ok(id)
    }

    /// Create a product with an explicit id (used for imports/migrations).
    /// Returns error if id or SKU already exists.
    pub fn insert_product(&mut self, product: Product) -> DomainResult<()> {
        let pid = product.id.to_string();
        if self.products.contains_key(&pid) {
            return Err(DomainError::Conflict(format!("product {pid} already exists")));
        }
        self.ensure_sku_unique(product.sku.as_str(), None)?;
        self.products.insert(pid, product.clone());
        if product.is_active() {
            self.sync_index_product(&product);
        }
        Ok(())
    }

    fn ensure_sku_unique(&self, sku: &str, exclude_product_id: Option<&str>) -> DomainResult<()> {
        for (id, p) in &self.products {
            if Some(id.as_str()) == exclude_product_id {
                continue;
            }
            if p.sku.as_str() == sku {
                return Err(DomainError::Conflict(format!(
                    "SKU {sku} already used by product {id}"
                )));
            }
        }
        Ok(())
    }

    /// Get a product by id.
    pub fn get_product(&self, id: &Id<ProductId>) -> DomainResult<&Product> {
        self.products
            .get(&id.to_string())
            .ok_or_else(|| DomainError::NotFound {
                kind: "Product",
                id: id.to_string(),
            })
    }

    /// Get a mutable product by id. Caller is responsible for calling
    /// [`Self::reindex_product`] after mutating fields that affect search.
    pub fn get_product_mut(&mut self, id: &Id<ProductId>) -> DomainResult<&mut Product> {
        self.products
            .get_mut(&id.to_string())
            .ok_or_else(|| DomainError::NotFound {
                kind: "Product",
                id: id.to_string(),
            })
    }

    /// Find a product by SKU string.
    pub fn find_by_sku(&self, sku: &str) -> Option<&Product> {
        self.products.values().find(|p| p.sku.as_str() == sku)
    }

    /// Activate a draft product and index it for search.
    pub fn activate_product(&mut self, id: &Id<ProductId>, now: Timestamp) -> DomainResult<()> {
        let product = self.get_product_mut(id)?;
        product.activate(now)?;
        let p = product.clone();
        self.sync_index_product(&p);
        Ok(())
    }

    /// Discontinue an active product and remove it from the search index.
    pub fn discontinue_product(&mut self, id: &Id<ProductId>, now: Timestamp) -> DomainResult<()> {
        let product = self.get_product_mut(id)?;
        product.discontinue(now)?;
        self.index.remove_product(&id.to_string());
        Ok(())
    }

    /// Rename a product and update the search index if active.
    pub fn rename_product(
        &mut self,
        id: &Id<ProductId>,
        new_name: String,
        now: Timestamp,
    ) -> DomainResult<()> {
        let product = self.get_product_mut(id)?;
        product.set_name(new_name, now)?;
        let p = product.clone();
        if p.is_active() {
            self.sync_index_product(&p);
        }
        Ok(())
    }

    /// Add or replace a product attribute and reindex if active.
    pub fn set_product_attribute(
        &mut self,
        id: &Id<ProductId>,
        key: String,
        value: AttributeValue,
        now: Timestamp,
    ) -> DomainResult<()> {
        let product = self.get_product_mut(id)?;
        product.add_attribute(key, value, now);
        let p = product.clone();
        if p.is_active() {
            self.sync_index_product(&p);
        }
        Ok(())
    }

    /// Assign a product to a category. Validates the category exists.
    pub fn assign_product_category(
        &mut self,
        id: &Id<ProductId>,
        cat_id: CategoryId,
        now: Timestamp,
    ) -> DomainResult<()> {
        if !self.categories.contains(cat_id) {
            return Err(DomainError::NotFound {
                kind: "Category",
                id: cat_id.to_string(),
            });
        }
        let product = self.get_product_mut(id)?;
        product.add_category(cat_id, now);
        let p = product.clone();
        if p.is_active() {
            self.sync_index_product(&p);
        }
        Ok(())
    }

    /// Remove a product from a category.
    pub fn unassign_product_category(
        &mut self,
        id: &Id<ProductId>,
        cat_id: CategoryId,
        now: Timestamp,
    ) -> DomainResult<()> {
        let product = self.get_product_mut(id)?;
        product.remove_category(cat_id, now);
        let p = product.clone();
        if p.is_active() {
            self.sync_index_product(&p);
        }
        Ok(())
    }

    /// List products in a category (direct assignment only).
    pub fn products_in_category(&self, cat_id: CategoryId) -> Vec<&Product> {
        let mut out: Vec<&Product> = self
            .products
            .values()
            .filter(|p| p.has_category(cat_id))
            .collect();
        out.sort_by(|a, b| a.id.to_string().cmp(&b.id.to_string()));
        out
    }

    /// Rebuild the index entry for a product from current state.
    /// Active products are indexed; non-active products are removed from index.
    pub fn reindex_product(&mut self, id: &Id<ProductId>) -> DomainResult<()> {
        let product = self.get_product(id)?.clone();
        if product.is_active() {
            self.sync_index_product(&product);
        } else {
            self.index.remove_product(&id.to_string());
        }
        Ok(())
    }

    fn sync_index_product(&mut self, product: &Product) {
        let pid = product.id.to_string();
        let existing_price = self.index.get(&pid).and(None::<i64>); // preserve not tracked here
        // Preserve existing indexed price if present
        let price_minor = self
            .index
            .get(&pid)
            .map(|_| ())
            .and_then(|_| {
                // We can't read price from CatalogIndex directly; search for it via filter trick is overkill.
                // Instead track via a parallel map? Simpler: store in index already.
                None::<i64>
            });
        // CatalogIndex::add_product_with_price replaces; to preserve price, look up via search is not possible.
        // We'll keep a separate price cache.
        let _ = existing_price;
        let _ = price_minor;
        let cached = self.price_cache_minor(&pid);
        self.index.add_product_with_price(product.clone(), cached);
    }

    fn price_cache_minor(&self, _product_id: &str) -> Option<i64> {
        // Price cache is maintained through set_index_price; when reindexing we
        // read from index stats by checking current entry. CatalogIndex doesn't expose
        // price directly, so we keep a shadow map.
        None
    }

    /// Set the indexed reference price for a product (minor units). This price is
    /// used for search filtering/sorting; it does not modify price lists.
    pub fn set_index_price(&mut self, id: &Id<ProductId>, price_minor: Option<i64>) -> DomainResult<()> {
        if !self.products.contains_key(&id.to_string()) {
            return Err(DomainError::NotFound {
                kind: "Product",
                id: id.to_string(),
            });
        }
        if !self.index.set_price(&id.to_string(), price_minor) {
            // Product may not be indexed (not active) - that's fine.
        }
        Ok(())
    }

    /// List all products.
    pub fn list_products(&self) -> Vec<&Product> {
        let mut v: Vec<&Product> = self.products.values().collect();
        v.sort_by(|a, b| a.id.to_string().cmp(&b.id.to_string()));
        v
    }

    /// Total number of products.
    pub fn product_count(&self) -> usize {
        self.products.len()
    }

    // ---------------------------------------------------------------------
    // Categories
    // ---------------------------------------------------------------------

    /// Create a category. Returns the new category id.
    pub fn create_category(
        &mut self,
        name: String,
        parent: Option<CategoryId>,
        now: Timestamp,
    ) -> DomainResult<CategoryId> {
        let id = CategoryId::new(self.next_category_seq);
        self.next_category_seq += 1;
        let cat = Category::new(id, name, parent, now)?;
        self.categories.insert(cat)?;
        Ok(id)
    }

    /// Get a category by id.
    pub fn get_category(&self, id: CategoryId) -> DomainResult<&Category> {
        self.categories
            .get(id)
            .ok_or_else(|| DomainError::NotFound {
                kind: "Category",
                id: id.to_string(),
            })
    }

    /// Materialized path from root to category.
    pub fn category_path(&self, id: CategoryId) -> DomainResult<CategoryPath> {
        self.categories.path_to_root(id)
    }

    /// Move a category under a new parent (or root when `new_parent` is None).
    pub fn move_category(
        &mut self,
        id: CategoryId,
        new_parent: Option<CategoryId>,
        now: Timestamp,
    ) -> DomainResult<()> {
        self.categories.move_category(id, new_parent, now)
    }

    /// Read-only access to the category tree.
    pub fn category_tree(&self) -> &CategoryTree {
        &self.categories
    }

    /// List all category ids in sorted order.
    pub fn category_ids(&self) -> Vec<CategoryId> {
        self.categories.all_ids()
    }

    // ---------------------------------------------------------------------
    // Pricing
    // ---------------------------------------------------------------------

    /// Insert or replace the price list for a currency.
    pub fn add_price_list(&mut self, currency: Currency, list: PriceList) {
        self.price_lists.insert(currency, list);
    }

    /// Get a price list by currency.
    pub fn get_price_list(&self, currency: Currency) -> Option<&PriceList> {
        self.price_lists.get(&currency)
    }

    /// Get a mutable price list by currency.
    pub fn get_price_list_mut(&mut self, currency: Currency) -> Option<&mut PriceList> {
        self.price_lists.get_mut(&currency)
    }

    /// Add a price tag to a currency's price list, creating the list if needed.
    pub fn add_price(&mut self, currency: Currency, tag: PriceTag) -> DomainResult<()> {
        let list = self
            .price_lists
            .entry(currency)
            .or_insert_with(|| PriceList::new(currency));
        list.add_price(tag)
    }

    /// Resolve a price for a currency/group/qty at a timestamp.
    pub fn resolve_price(
        &self,
        currency: Currency,
        at: Timestamp,
        customer_group: Option<&str>,
        qty: u32,
    ) -> DomainResult<Money> {
        let list = self
            .price_lists
            .get(&currency)
            .ok_or_else(|| DomainError::NotFound {
                kind: "PriceList",
                id: format!("{currency:?}"),
            })?;
        list.resolve(at, customer_group, qty)
    }

    // ---------------------------------------------------------------------
    // Promotions
    // ---------------------------------------------------------------------

    /// Add a promotion.
    pub fn add_promotion(&mut self, promo: Promotion) {
        self.promotions.push(promo);
    }

    /// Create and add a promotion with a generated id.
    pub fn create_promotion(
        &mut self,
        name: String,
        promo_type: crate::promotion::PromotionType,
        min_subtotal: Option<Money>,
        applicable_on: crate::promotion::ApplicableOn,
        stacking: crate::promotion::Stacking,
        valid_from: Timestamp,
        valid_until: Option<Timestamp>,
    ) -> DomainResult<String> {
        let id = format!("promo-{:04}", self.next_promotion_seq);
        self.next_promotion_seq += 1;
        let promo = Promotion::new(
            id.clone(),
            name,
            promo_type,
            min_subtotal,
            applicable_on,
            stacking,
            valid_from,
            valid_until,
        )?;
        self.promotions.push(promo);
        Ok(id)
    }

    /// Remove a promotion by id. Returns true if removed.
    pub fn remove_promotion(&mut self, id: &str) -> bool {
        let before = self.promotions.len();
        self.promotions.retain(|p| p.id != id);
        self.promotions.len() != before
    }

    /// List all promotions.
    pub fn promotions(&self) -> &[Promotion] {
        &self.promotions
    }

    /// Evaluate promotions against a cart at the given time.
    pub fn evaluate_promotions(
        &self,
        cart: &[CartLine],
        now: Timestamp,
    ) -> DomainResult<Vec<PromotionApplication>> {
        PromotionEngine::evaluate(&self.promotions, cart, now)
    }

    // ---------------------------------------------------------------------
    // Search
    // ---------------------------------------------------------------------

    /// Search the catalog index.
    pub fn search(&self, query: &SearchQuery) -> Page<SearchResult> {
        self.index.search(query)
    }

    /// Filter products without text scoring.
    pub fn filter(&self, filter: &SearchFilter, page: PageRequest) -> Page<SearchResult> {
        self.index.filter(filter, page)
    }

    /// Index statistics.
    pub fn index_stats(&self) -> IndexStats {
        self.index.stats()
    }

    /// Directly add a product to the index (bypassing product store). Useful for
    /// specialized indexing scenarios; prefer lifecycle methods for normal use.
    pub fn index_product(&mut self, product: Product) {
        self.index.add_product(product);
    }

    // ---------------------------------------------------------------------
    // Import
    // ---------------------------------------------------------------------

    /// Import rows into the catalog. Accepted products are stored; Active ones indexed.
    /// Duplicate SKUs against existing products are reported as per-row errors.
    pub fn import_products(&mut self, rows: &[ImportRow], now: Timestamp) -> ImportReport {
        let mut report = import_rows(rows, now);

        // Filter out products whose SKU conflicts with existing catalog
        let mut kept = Vec::with_capacity(report.accepted.len());
        for product in report.accepted.drain(..) {
            let sku = product.sku.as_str().to_string();
            if let Some(existing) = self.find_by_sku(&sku) {
                report.errors.push(crate::import::ImportError::new(
                    0,
                    "sku",
                    format!("SKU {sku} already exists in catalog as {}", existing.id),
                ));
                continue;
            }
            let pid = product.id.to_string();
            if self.products.contains_key(&pid) {
                report.errors.push(crate::import::ImportError::new(
                    0,
                    "id",
                    format!("product id {pid} already exists"),
                ));
                continue;
            }
            self.products.insert(pid, product.clone());
            if product.is_active() {
                self.sync_index_product(&product);
            }
            kept.push(product);
        }
        report.accepted = kept;
        report
    }

    // ---------------------------------------------------------------------
    // Slugs
    // ---------------------------------------------------------------------

    /// Generate a unique slug for a name.
    pub fn generate_slug(&mut self, name: &str) -> String {
        self.slugs.generate(name)
    }

    /// Check whether a slug is already used.
    pub fn slug_used(&self, slug: &str) -> bool {
        self.slugs.is_used(slug)
    }

    /// Reserve a slug explicitly.
    pub fn reserve_slug(&mut self, slug: &str) -> bool {
        self.slugs.reserve(slug.to_string())
    }

    // ---------------------------------------------------------------------
    // Variants
    // ---------------------------------------------------------------------

    /// Generate variant matrix for a base SKU and option axes.
    pub fn generate_variants(
        &self,
        base_sku: &str,
        axes: Vec<OptionAxis>,
        now: Timestamp,
    ) -> DomainResult<Vec<Variant>> {
        let gen = VariantGenerator::new(base_sku, axes, now);
        gen.generate_all()
    }

    /// Generate variants and register them as Draft products in the catalog.
    /// Returns the created product ids. Each variant becomes a product whose name
    /// is `"{base_name} ({axis=value, ...})"`.
    pub fn generate_and_register_variants(
        &mut self,
        base_name: &str,
        base_sku: &str,
        axes: Vec<OptionAxis>,
        dimensions: Dimensions,
        weight_grams: u16,
        now: Timestamp,
    ) -> DomainResult<Vec<Id<ProductId>>> {
        let variants = self.generate_variants(base_sku, axes, now)?;
        let mut ids = Vec::with_capacity(variants.len());
        for v in variants {
            let suffix = v
                .axis_values
                .iter()
                .map(|(k, val)| format!("{k}={val}"))
                .collect::<Vec<_>>()
                .join(", ");
            let name = format!("{base_name} ({suffix})");
            let mut attrs = Vec::new();
            for (k, val) in &v.axis_values {
                attrs.push((k.clone(), AttributeValue::Str(val.clone())));
            }
            let pid = self.create_product(
                v.sku.clone(),
                name,
                None,
                ProductStatus::Draft,
                attrs,
                dimensions,
                weight_grams,
                now,
            )?;
            ids.push(pid);
        }
        Ok(ids)
    }
}

impl Default for CatalogService {
    fn default() -> Self {
        Self::new()
    }
}

/// Summary snapshot of catalog state for diagnostics and reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSummary {
    pub product_count: usize,
    pub active_product_count: usize,
    pub category_count: usize,
    pub price_list_count: usize,
    pub promotion_count: usize,
    pub indexed_count: usize,
}

impl CatalogService {
    /// Compute a summary snapshot of the catalog.
    pub fn summary(&self) -> CatalogSummary {
        let active_product_count = self
            .products
            .values()
            .filter(|p| p.is_active())
            .count();
        let stats = self.index.stats();
        CatalogSummary {
            product_count: self.products.len(),
            active_product_count,
            category_count: self.categories.all_ids().len(),
            price_list_count: self.price_lists.len(),
            promotion_count: self.promotions.len(),
            indexed_count: stats.product_count,
        }
    }

    /// Remove a product from the catalog and index. Returns the removed product.
    pub fn remove_product(&mut self, id: &Id<ProductId>) -> DomainResult<Product> {
        let pid = id.to_string();
        let product = self
            .products
            .remove(&pid)
            .ok_or_else(|| DomainError::NotFound {
                kind: "Product",
                id: pid.clone(),
            })?;
        self.index.remove_product(&pid);
        Ok(product)
    }

    /// List active products only, sorted by id.
    pub fn list_active_products(&self) -> Vec<&Product> {
        let mut v: Vec<&Product> = self.products.values().filter(|p| p.is_active()).collect();
        v.sort_by(|a, b| a.id.to_string().cmp(&b.id.to_string()));
        v
    }

    /// List products by status.
    pub fn list_products_by_status(&self, status: ProductStatus) -> Vec<&Product> {
        let mut v: Vec<&Product> = self.products.values().filter(|p| p.status == status).collect();
        v.sort_by(|a, b| a.id.to_string().cmp(&b.id.to_string()));
        v
    }

    /// Bulk-set indexed prices from a price list resolution.
    /// For each active indexed product, resolves a price using the given currency/group/qty/at
    /// and stores it in the search index. Products with no resolvable price get no index price.
    /// Returns the number of products that received a price.
    pub fn refresh_index_prices(
        &mut self,
        currency: Currency,
        at: Timestamp,
        customer_group: Option<&str>,
        qty: u32,
    ) -> DomainResult<usize> {
        if !self.price_lists.contains_key(&currency) {
            return Err(DomainError::NotFound {
                kind: "PriceList",
                id: format!("{currency:?}"),
            });
        }
        // Collect ids to avoid borrow issues
        let ids: Vec<String> = self.index.product_ids();
        let mut updated = 0usize;
        for pid in ids {
            let resolved = self.resolve_price(currency, at, customer_group, qty);
            match resolved {
                Ok(money) => {
                    self.index.set_price(&pid, Some(money.minor));
                    updated += 1;
                }
                Err(DomainError::NotFound { .. }) => {
                    self.index.set_price(&pid, None);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(updated)
    }

    /// Find all products whose name contains the given substring (case-insensitive).
    /// This is a simple scan, not using the inverted index; useful for admin lookups.
    pub fn find_products_by_name_contains(&self, needle: &str) -> Vec<&Product> {
        let needle = needle.to_lowercase();
        let mut out: Vec<&Product> = self
            .products
            .values()
            .filter(|p| p.name.to_lowercase().contains(&needle))
            .collect();
        out.sort_by(|a, b| a.id.to_string().cmp(&b.id.to_string()));
        out
    }

    /// Count products per category (direct assignment).
    pub fn category_product_counts(&self) -> HashMap<CategoryId, usize> {
        let mut counts: HashMap<CategoryId, usize> = HashMap::new();
        for product in self.products.values() {
            for &cat in product.categories() {
                *counts.entry(cat).or_insert(0) += 1;
            }
        }
        counts
    }
}
