import type { Principal, Role, RouteContext } from "../http/context";
import { requireUser } from "../http/guards";
import { DomainError } from "../util/result";

export type Permission =
  | "account:manage"
  | "customers:read"
  | "customers:write"
  | "orders:read"
  | "orders:write"
  | "payments:refund"
  | "promotions:write"
  | "notifications:read"
  | "reports:read"
  | "catalog:import"
  | "audit:read"
  | "flags:write"
  | "settings:write";

const CUSTOMER: readonly Permission[] = ["account:manage"];

const STAFF: readonly Permission[] = [
  "customers:read",
  "customers:write",
  "orders:read",
  "orders:write",
  "payments:refund",
  "promotions:write",
  "notifications:read",
  "reports:read",
  "catalog:import",
  "audit:read",
];

/** Admins hold every permission, including the ones that change how the shop behaves. */
const MATRIX: Record<Role, ReadonlySet<Permission>> = {
  customer: new Set(CUSTOMER),
  staff: new Set(STAFF),
  admin: new Set<Permission>([...CUSTOMER, ...STAFF, "flags:write", "settings:write"]),
};

export function can(role: Role, permission: Permission): boolean {
  return MATRIX[role].has(permission);
}

export function permissionsOf(role: Role): Permission[] {
  return [...MATRIX[role]].sort();
}

/** 401 without a session, 403 when the caller's role lacks the permission. */
export function requirePermission(ctx: RouteContext, permission: Permission): Principal {
  const principal = requireUser(ctx);
  if (!can(principal.role, permission)) throw new DomainError("forbidden", `missing permission ${permission}`);
  return principal;
}
