import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { parseSearchQuery, type SearchQuery } from "./query";
import { registerSearchRoutes } from "./routes";
import { SearchService, type DescriptionPort, type SearchResult } from "./search-service";
import { suggest, type Suggestion } from "./suggest";

export type { SearchHit, SearchResult } from "./search-service";
export type { SearchQuery } from "./query";
export type { Suggestion } from "./suggest";

export interface SearchPorts {
  description?: DescriptionPort;
}

export interface SearchModule {
  /** Accepts a full query or just the fields to override (defaults: relevance, first 24). */
  search(query: Partial<SearchQuery>): SearchResult;
  suggest(prefix: string): Suggestion[];
  register(router: Router): void;
}

export function createSearchModule(p: Platform, ports: SearchPorts = {}): SearchModule {
  const description = ports.description ?? (() => undefined);
  const service = new SearchService(p, description);
  return {
    search: (query) => service.search({ ...parseSearchQuery(new URLSearchParams()), ...query }),
    suggest: (prefix) => suggest(p.deps.catalog.all(), prefix),
    register: (router) => registerSearchRoutes(router, service, description),
  };
}
