# Worker w1 — crate `depot-catalog`

Your crate: `target/crates/depot-catalog/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Product catalog. Modules: product (Product, Sku, attributes, dimensions/weight in grams+mm, status lifecycle Draft/Active/Discontinued), category tree (parent/child, path, move with cycle detection), variant (option axes like size/color, variant matrix generation), pricing (price lists per currency, tiered/volume prices, customer-group prices, validity windows by Timestamp, price resolution order), promotion rules (percentage/fixed/buy-x-get-y, min subtotal, stacking rules, applied against a cart-like line list), search (tokenizer, inverted index, filters by category/price/attribute, sort, paging with depot-core Page), slug generation, catalog import validation (rows -> products with per-row errors), a CatalogService facade tying it together.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
