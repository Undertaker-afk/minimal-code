import { requirePermission } from "../auth/permissions";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import { pageRequest, paginate } from "../util/pagination";
import { DomainError } from "../util/result";
import type { CustomerService } from "./customer-service";
import type { Segment } from "./types";

const SEGMENTS: readonly Segment[] = ["new", "regular", "vip", "dormant"];

function parseSegment(raw: string | null): Segment | undefined {
  if (!raw) return undefined;
  if (!(SEGMENTS as readonly string[]).includes(raw)) throw DomainError.invalid(`segment must be one of ${SEGMENTS.join(", ")}`);
  return raw as Segment;
}

export function registerAdminRoutes(router: Router, customers: CustomerService): void {
  router.get("/api/admin/customers", (ctx) => {
    requirePermission(ctx, "customers:read");
    const filter = { q: ctx.query.get("q") ?? undefined, segment: parseSegment(ctx.query.get("segment")) };
    return json(paginate(customers.list(filter), pageRequest(ctx.query)));
  });

  router.get("/api/admin/customers/:id", (ctx) => {
    requirePermission(ctx, "customers:read");
    const id = ctx.params.id;
    const customer = customers.require(id);
    return json({ ...customer, segment: customers.segmentOf(id), stats: customers.stats(id), addresses: customers.listAddresses(id) });
  });
}
