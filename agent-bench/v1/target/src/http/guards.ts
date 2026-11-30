import { DomainError } from "../util/result";
import type { Principal, Role, RouteContext } from "./context";

export function requireUser(ctx: RouteContext): Principal {
  if (!ctx.principal) throw new DomainError("unauthorized", "sign in required");
  return ctx.principal;
}

/** Throws unless the caller has one of the roles. "admin" implicitly has every role. */
export function requireRole(ctx: RouteContext, ...roles: Role[]): Principal {
  const p = requireUser(ctx);
  if (p.role !== "admin" && !roles.includes(p.role)) throw new DomainError("forbidden", `requires role ${roles.join(" or ")}`);
  return p;
}

/** Customers may only access their own account; staff and admins may access any. */
export function requireCustomerAccess(ctx: RouteContext, customerId: string): Principal {
  const p = requireUser(ctx);
  if (p.role === "customer" && p.customerId !== customerId) throw new DomainError("forbidden", "not your account");
  return p;
}
