import { DomainError } from "./result";

export interface Page<T> {
  items: T[];
  total: number;
  limit: number;
  offset: number;
}

export interface PageRequest {
  limit: number;
  offset: number;
}

/** Reads `limit`/`offset` from query params for the /api routes. */
export function pageRequest(params: URLSearchParams, defaults = { limit: 25, max: 200 }): PageRequest {
  const read = (name: string, fallback: number, min: number, max: number) => {
    const raw = params.get(name);
    if (raw === null || raw === "") return fallback;
    const n = Number(raw);
    if (!Number.isInteger(n) || n < min || n > max) throw DomainError.invalid(`${name} must be an integer between ${min} and ${max}`);
    return n;
  };
  return { limit: read("limit", defaults.limit, 1, defaults.max), offset: read("offset", 0, 0, Number.MAX_SAFE_INTEGER) };
}

export function paginate<T>(items: readonly T[], req: PageRequest): Page<T> {
  return { items: items.slice(req.offset, req.offset + req.limit), total: items.length, limit: req.limit, offset: req.offset };
}

/** Opaque cursor pagination over items ordered by a stable string key. */
export function encodeCursor(key: string): string {
  return Buffer.from(key, "utf8").toString("base64url");
}

export function decodeCursor(cursor: string): string {
  return Buffer.from(cursor, "base64url").toString("utf8");
}
