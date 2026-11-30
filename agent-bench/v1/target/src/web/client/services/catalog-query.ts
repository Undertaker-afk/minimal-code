import type { PageOf, Product } from "../types";

export type SortKey = "relevance" | "price_asc" | "price_desc" | "name";
const SORTS: readonly SortKey[] = ["relevance", "price_asc", "price_desc", "name"];

/** Catalog state, mirrored in the page URL. Prices are cents. */
export interface CatalogQuery {
  q: string;
  category?: string;
  minPrice?: number;
  maxPrice?: number;
  sort: SortKey;
  page: number;
  pageSize: number;
}

export interface CatalogResult {
  items: Product[];
  total: number;
  page: number;
  pageCount: number;
  /** Categories available for filtering (from the full list when known). */
  categories: string[];
}

export const PAGE_SIZE = 12;

function int(value: string | null): number | undefined {
  if (value === null || value === "") return undefined;
  const n = Number(value);
  return Number.isInteger(n) && n >= 0 ? n : undefined;
}

export function parseCatalogQuery(params: URLSearchParams, pageSize = PAGE_SIZE): CatalogQuery {
  const sort = params.get("sort") as SortKey | null;
  return {
    q: (params.get("q") ?? "").trim(),
    category: params.get("category") || undefined,
    minPrice: int(params.get("minPrice")),
    maxPrice: int(params.get("maxPrice")),
    sort: sort && SORTS.includes(sort) ? sort : "relevance",
    page: Math.max(1, int(params.get("page")) ?? 1),
    pageSize,
  };
}

/** URL representation for the address bar (defaults omitted). */
export function catalogSearch(q: CatalogQuery): string {
  const p = new URLSearchParams();
  if (q.q) p.set("q", q.q);
  if (q.category) p.set("category", q.category);
  if (q.minPrice !== undefined) p.set("minPrice", String(q.minPrice));
  if (q.maxPrice !== undefined) p.set("maxPrice", String(q.maxPrice));
  if (q.sort !== "relevance") p.set("sort", q.sort);
  if (q.page > 1) p.set("page", String(q.page));
  const s = p.toString();
  return s ? `?${s}` : "";
}

/** Parameters for servers that filter and paginate `GET /products` (or `/api/search`) themselves. */
export function serverParams(q: CatalogQuery): URLSearchParams {
  const p = new URLSearchParams();
  if (q.category) p.set("category", q.category);
  if (q.minPrice !== undefined) p.set("minPrice", String(q.minPrice));
  if (q.maxPrice !== undefined) p.set("maxPrice", String(q.maxPrice));
  if (q.q) p.set("q", q.q);
  if (q.sort !== "relevance") p.set("sort", q.sort);
  p.set("limit", String(q.pageSize));
  p.set("offset", String((q.page - 1) * q.pageSize));
  return p;
}

function matchesText(p: Product, text: string): boolean {
  const needle = text.toLowerCase();
  return [p.name, p.category, p.sku, ...p.tags].some((field) => field.toLowerCase().includes(needle));
}

export function filterProducts(products: Product[], q: CatalogQuery): Product[] {
  return products.filter(
    (p) =>
      (!q.category || p.category === q.category) &&
      (q.minPrice === undefined || p.price >= q.minPrice) &&
      (q.maxPrice === undefined || p.price <= q.maxPrice) &&
      (!q.q || matchesText(p, q.q)),
  );
}

export function sortProducts(products: Product[], sort: SortKey): Product[] {
  const out = [...products];
  if (sort === "price_asc") out.sort((a, b) => a.price - b.price || a.name.localeCompare(b.name));
  else if (sort === "price_desc") out.sort((a, b) => b.price - a.price || a.name.localeCompare(b.name));
  else if (sort === "name") out.sort((a, b) => a.name.localeCompare(b.name));
  return out;
}

const pageCount = (total: number, size: number) => Math.max(1, Math.ceil(total / size));

export function isPage<T>(value: unknown): value is PageOf<T> {
  return !!value && typeof value === "object" && Array.isArray((value as PageOf<T>).items) && typeof (value as PageOf<T>).total === "number";
}

/**
 * Turns a `GET /products` response into one page of results. A plain array is filtered, sorted and
 * paginated here; a paginated object was already shaped by the server and is used as-is.
 */
export function resolveCatalog(response: Product[] | PageOf<Product>, q: CatalogQuery): CatalogResult {
  if (isPage<Product>(response)) {
    const categories = [...new Set(response.items.map((p) => p.category))].sort();
    if (q.category && !categories.includes(q.category)) categories.push(q.category);
    return { items: response.items, total: response.total, page: q.page, pageCount: pageCount(response.total, q.pageSize), categories };
  }
  const categories = [...new Set(response.map((p) => p.category))].sort();
  const matched = sortProducts(filterProducts(response, q), q.sort);
  const pages = pageCount(matched.length, q.pageSize);
  const page = Math.min(q.page, pages);
  const start = (page - 1) * q.pageSize;
  return { items: matched.slice(start, start + q.pageSize), total: matched.length, page, pageCount: pages, categories };
}
