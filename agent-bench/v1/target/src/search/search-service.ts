import type { Product } from "../csv";
import type { Platform } from "../platform/platform";
import { sortBy } from "../util/collections";
import { computeFacets, type Facets } from "./facets";
import { InvertedIndex, type Expansion } from "./inverted-index";
import type { SearchQuery } from "./query";
import { scoreQueryTerm } from "./ranking";
import { tokenize } from "./tokenizer";

export type DescriptionPort = (sku: string) => string | undefined;

export interface SearchHit extends Product {
  score: number;
  inStock: boolean;
}

export interface SearchResult {
  items: SearchHit[];
  total: number;
  limit: number;
  offset: number;
  facets: Facets;
  didYouMean?: string;
}

/**
 * Full-text product search. The index is rebuilt lazily whenever the catalog size changes
 * (the core catalog only ever grows, so the product count is a sufficient version).
 */
export class SearchService {
  private index = new InvertedIndex();
  private version = -1;

  constructor(private readonly p: Platform, private readonly description: DescriptionPort = () => undefined) {}

  private ensureIndex(): InvertedIndex {
    const products = this.p.deps.catalog.all();
    if (products.length === this.version) return this.index;
    const index = new InvertedIndex();
    for (const prod of products) {
      index.add(prod.sku, {
        name: tokenize(prod.name),
        category: tokenize(prod.category),
        tags: prod.tags.flatMap(tokenize),
        description: tokenize(this.description(prod.sku) ?? ""),
      });
    }
    this.index = index;
    this.version = products.length;
    return index;
  }

  /** Scores every product matching all query terms; an empty query matches everything with score 0. */
  match(q: string): { scores: Map<string, number>; corrected?: string } {
    const index = this.ensureIndex();
    const terms = tokenize(q);
    if (terms.length === 0) return { scores: new Map(this.p.deps.catalog.all().map((p) => [p.sku, 0])) };
    let scores: Map<string, number> | undefined;
    const correctedTerms: string[] = [];
    let corrected = false;
    for (const term of terms) {
      const expansions = index.expand(term);
      const typo = expansions.length > 0 && expansions.every((e) => e.kind === "typo");
      if (typo) corrected = true;
      correctedTerms.push(typo ? bestCorrection(expansions) : term);
      const termScores = scoreQueryTerm(index, expansions);
      const next = new Map<string, number>();
      for (const [sku, s] of termScores) {
        if (!scores || scores.has(sku)) next.set(sku, (scores?.get(sku) ?? 0) + s);
      }
      scores = next;
    }
    return { scores: scores ?? new Map(), corrected: corrected ? correctedTerms.join(" ") : undefined };
  }

  search(query: SearchQuery): SearchResult {
    const { scores, corrected } = this.match(query.q);
    const { catalog, inventory } = this.p.deps;
    const matched = [...scores.keys()].map((sku) => catalog.require(sku));
    const filtered = matched.filter(
      (prod) =>
        (!query.category || prod.category === query.category) &&
        (!query.tag || prod.tags.includes(query.tag)) &&
        (query.minPrice === undefined || prod.price >= query.minPrice) &&
        (query.maxPrice === undefined || prod.price <= query.maxPrice) &&
        (!query.inStock || inventory.available(prod.sku) > 0),
    );
    const hits = filtered.map((prod) => ({ ...prod, score: round(scores.get(prod.sku) ?? 0), inStock: inventory.available(prod.sku) > 0 }));
    const sorted = sortHits(hits, query.sort);
    return {
      items: sorted.slice(query.offset, query.offset + query.limit),
      total: sorted.length,
      limit: query.limit,
      offset: query.offset,
      facets: computeFacets(matched),
      ...(corrected ? { didYouMean: corrected } : {}),
    };
  }
}

function bestCorrection(expansions: Expansion[]): string {
  return expansions.map((e) => e.term).sort((a, b) => a.length - b.length || a.localeCompare(b))[0];
}

const round = (n: number) => Math.round(n * 1000) / 1000;

function sortHits(hits: SearchHit[], sort: SearchQuery["sort"]): SearchHit[] {
  switch (sort) {
    case "price_asc":
      return sortBy(hits, (h) => h.price, (h) => h.name);
    case "price_desc":
      return sortBy(hits, (h) => -h.price, (h) => h.name);
    case "name":
      return sortBy(hits, (h) => h.name.toLowerCase());
    default:
      return sortBy(hits, (h) => -h.score, (h) => h.name.toLowerCase());
  }
}
