import { DomainError } from "../util/result";
import type { Middleware, RouteContext, RouteHandler } from "./context";
import { problem } from "./respond";

type Method = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";

interface Route {
  method: Method;
  pattern: string;
  segments: string[];
  handler: RouteHandler;
}

export interface Match {
  handler: RouteHandler;
  params: Record<string, string>;
}

/** Splits a path into decoded, non-empty segments. */
export function splitPath(path: string): string[] {
  return path.split("/").filter(Boolean).map((s) => decodeURIComponent(s));
}

/** Matches `/api/customers/:id/addresses` style patterns; `*rest` captures the remainder. */
export function matchPattern(segments: string[], path: string[]): Record<string, string> | undefined {
  const params: Record<string, string> = {};
  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i];
    if (seg.startsWith("*")) {
      params[seg.slice(1)] = path.slice(i).join("/");
      return params;
    }
    const part = path[i];
    if (part === undefined) return undefined;
    if (seg.startsWith(":")) params[seg.slice(1)] = part;
    else if (seg !== part) return undefined;
  }
  return path.length === segments.length ? params : undefined;
}

/**
 * Small method + path router for the /api extension routes. Literal segments win over
 * parameters because routes are tried in registration order and more specific routes are
 * registered first by each domain.
 */
export class Router {
  private routes: Route[] = [];
  private middleware: Middleware[] = [];

  use(mw: Middleware): this {
    this.middleware.push(mw);
    return this;
  }

  on(method: Method, pattern: string, handler: RouteHandler): this {
    this.routes.push({ method, pattern, segments: splitPath(pattern), handler });
    return this;
  }

  get = (pattern: string, handler: RouteHandler) => this.on("GET", pattern, handler);
  post = (pattern: string, handler: RouteHandler) => this.on("POST", pattern, handler);
  put = (pattern: string, handler: RouteHandler) => this.on("PUT", pattern, handler);
  patch = (pattern: string, handler: RouteHandler) => this.on("PATCH", pattern, handler);
  delete = (pattern: string, handler: RouteHandler) => this.on("DELETE", pattern, handler);

  /** Finds the route for a request. `allowed` lists methods when only the path matched. */
  match(method: string, pathname: string): Match | { allowed: string[] } | undefined {
    const path = splitPath(pathname);
    const allowed: string[] = [];
    for (const r of this.routes) {
      const params = matchPattern(r.segments, path);
      if (!params) continue;
      if (r.method === method) return { handler: r.handler, params };
      allowed.push(r.method);
    }
    return allowed.length ? { allowed } : undefined;
  }

  /**
   * Handles a request, or returns undefined if no route matches the path.
   * DomainErrors become JSON error responses; any other error propagates to the caller.
   */
  async handle(base: Omit<RouteContext, "params">): Promise<Response | undefined> {
    const m = this.match(base.req.method, base.url.pathname);
    if (!m) return undefined;
    if ("allowed" in m) return problem(405, "method_not_allowed", `method ${base.req.method} not allowed`, { allowed: m.allowed });
    const ctx: RouteContext = { ...base, params: m.params };
    // Errors are converted at the innermost level so middleware sees (and can decorate) error responses too.
    const chain = this.middleware.reduceRight<() => Promise<Response>>(
      (next, mw) => () => mw(ctx, next),
      () => toResponse(async () => m.handler(ctx)),
    );
    return toResponse(chain);
  }

  get size(): number {
    return this.routes.length;
  }
}

/** Runs `fn`, turning a thrown DomainError into its JSON error response. Other errors propagate. */
async function toResponse(fn: () => Promise<Response>): Promise<Response> {
  try {
    return await fn();
  } catch (e) {
    if (e instanceof DomainError) return problem(e.status, e.kind, e.message, e.issues.length ? { issues: e.issues } : {});
    throw e;
  }
}
