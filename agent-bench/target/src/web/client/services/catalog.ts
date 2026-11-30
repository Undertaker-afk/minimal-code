import type { ApiClient } from "../core/api";
import type { PageOf, Product } from "../types";
import { resolveCatalog, serverParams, type CatalogQuery, type CatalogResult } from "./catalog-query";

export interface Facet {
  value: string;
  count: number;
}

export interface CatalogView extends CatalogResult {
  facets?: { categories: Facet[] };
  didYouMean?: string;
}

interface SearchResponse extends PageOf<Product> {
  facets?: { categories: Facet[] };
  didYouMean?: string;
}

/**
 * Text queries go to `/api/search` (ranked, typo tolerant, with facets). If search is unavailable
 * the catalog falls back to `GET /products`, which may be a plain list filtered client-side.
 */
export async function loadCatalog(api: ApiClient, q: CatalogQuery, signal?: AbortSignal): Promise<CatalogView> {
  if (q.q) {
    try {
      const res = await api.get<SearchResponse>(`/api/search?${serverParams(q)}`, signal);
      const base = resolveCatalog(res, q);
      const categories = res.facets?.categories.map((f) => f.value) ?? base.categories;
      return { ...base, categories, facets: res.facets, didYouMean: res.didYouMean };
    } catch (err) {
      if ((err as Error).name === "AbortError") throw err;
    }
  }
  const res = await api.get<Product[] | PageOf<Product>>(`/products?${serverParams(q)}`, signal);
  return resolveCatalog(res, q);
}

const productCache = new Map<string, Promise<Product | undefined>>();

/** Cached `GET /products/:sku`; resolves undefined for unknown skus. */
export function productBySku(api: ApiClient, sku: string): Promise<Product | undefined> {
  let hit = productCache.get(sku);
  if (!hit) {
    hit = api.get<Product>(`/products/${encodeURIComponent(sku)}`).catch(() => {
      productCache.delete(sku);
      return undefined;
    });
    productCache.set(sku, hit);
  }
  return hit;
}

export interface ProductInfo {
  description: string;
  stock: number;
  inStock: boolean;
  related: Product[];
}

/** Optional enrichment; the product page renders without it. */
export function productInfo(api: ApiClient, sku: string, signal?: AbortSignal): Promise<ProductInfo | undefined> {
  return api.get<ProductInfo>(`/api/products/${encodeURIComponent(sku)}/info`, signal).catch(() => undefined);
}
