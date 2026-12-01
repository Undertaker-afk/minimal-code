import type { AppDeps } from "../server";

export type Role = "customer" | "staff" | "admin";

/** Who is calling. Set by the auth middleware from the `Authorization: Bearer` header. */
export interface Principal {
  userId: string;
  email: string;
  role: Role;
  /** Linked customer account, for role "customer". */
  customerId?: string;
  sessionId: string;
}

export interface RouteContext {
  req: Request;
  url: URL;
  /** Path parameters, e.g. `{ id: "cus_1" }` for `/api/customers/:id`. */
  params: Record<string, string>;
  query: URLSearchParams;
  deps: AppDeps;
  requestId: string;
  principal?: Principal;
}

export type RouteHandler = (ctx: RouteContext) => Response | Promise<Response>;

/** Middleware wraps the matched handler; call `next()` to continue. */
export type Middleware = (ctx: RouteContext, next: () => Promise<Response>) => Promise<Response>;
