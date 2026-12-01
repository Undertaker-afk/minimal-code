import type { Product } from "../csv";
import { topN } from "../util/collections";

/** Products sharing the category (weighted 2) and tags (1 each) with `product`. */
export function relatedProducts(product: Product, all: Product[], limit = 4): Product[] {
  const tags = new Set(product.tags);
  const score = (p: Product) => (p.category === product.category ? 2 : 0) + p.tags.filter((t) => tags.has(t)).length;
  const candidates = all.filter((p) => p.sku !== product.sku && score(p) > 0);
  return topN(
    candidates.sort((a, b) => a.sku.localeCompare(b.sku)),
    limit,
    score,
  );
}
