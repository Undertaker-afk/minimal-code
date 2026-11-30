import type { Cents } from "../money";
import { pageRequest, type PageRequest } from "../util/pagination";
import { DomainError } from "../util/result";

export type SearchSort = "relevance" | "price_asc" | "price_desc" | "name";
const SORTS: SearchSort[] = ["relevance", "price_asc", "price_desc", "name"];

export interface SearchQuery extends PageRequest {
  q: string;
  category?: string;
  tag?: string;
  minPrice?: Cents;
  maxPrice?: Cents;
  inStock: boolean;
  sort: SearchSort;
}

function cents(params: URLSearchParams, name: string): Cents | undefined {
  const raw = params.get(name);
  if (raw === null || raw === "") return undefined;
  const n = Number(raw);
  if (!Number.isInteger(n) || n < 0) throw DomainError.invalid(`${name} must be a non-negative integer number of cents`);
  return n;
}

/** Parses `/api/search` query parameters. Prices are integer cents. */
export function parseSearchQuery(params: URLSearchParams): SearchQuery {
  const sort = (params.get("sort") || "relevance") as SearchSort;
  if (!SORTS.includes(sort)) throw DomainError.invalid(`sort must be one of ${SORTS.join(", ")}`);
  const q = (params.get("q") ?? "").trim();
  if (q.length > 200) throw DomainError.invalid("q must have at most 200 characters");
  const minPrice = cents(params, "minPrice");
  const maxPrice = cents(params, "maxPrice");
  if (minPrice !== undefined && maxPrice !== undefined && minPrice > maxPrice) throw DomainError.invalid("minPrice must not exceed maxPrice");
  const inStock = params.get("inStock");
  return {
    q,
    category: params.get("category") || undefined,
    tag: params.get("tag") || undefined,
    minPrice,
    maxPrice,
    inStock: inStock === "1" || inStock === "true",
    sort,
    ...pageRequest(params, { limit: 24, max: 100 }),
  };
}
