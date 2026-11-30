import { LruCache } from "./cache";
import type { Product } from "./csv";

export class Catalog {
  private products = new Map<string, Product>();
  private searchCache = new LruCache<string, Product[]>(100);

  constructor(products: Product[] = []) {
    for (const p of products) this.add(p);
  }

  add(product: Product): void {
    if (this.products.has(product.sku)) throw new Error(`duplicate sku: ${product.sku}`);
    this.products.set(product.sku, product);
    this.searchCache.clear();
  }

  get(sku: string): Product | undefined {
    return this.products.get(sku);
  }

  /** Throws if the product does not exist. */
  require(sku: string): Product {
    const p = this.products.get(sku);
    if (!p) throw new Error(`unknown product: ${sku}`);
    return p;
  }

  all(): Product[] {
    return [...this.products.values()];
  }

  /** Case-insensitive search over name and tags. */
  search(query: string): Product[] {
    const q = query.trim().toLowerCase();
    const hit = this.searchCache.get(q);
    if (hit) return hit;
    const result = this.all().filter(
      (p) => p.name.toLowerCase().includes(q) || p.tags.some((t) => t.toLowerCase() === q),
    );
    this.searchCache.set(q, result);
    return result;
  }
}
