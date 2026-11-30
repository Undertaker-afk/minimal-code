import { readBody } from "../http/body";
import { requireRole } from "../http/guards";
import { created, json } from "../http/respond";
import type { Router } from "../http/router";
import { CARRIERS, type CarrierId } from "../shipping/carriers";
import { TRACKING_STATUSES } from "../shipping/tracking";
import { pageRequest, paginate } from "../util/pagination";
import { DomainError } from "../util/result";
import { literal, object, optional, string } from "../util/schema";
import { fold } from "../util/text";
import type { FulfilmentRouteDeps } from "./routes";
import type { Shipments } from "./shipments";
import { ORDER_STATUSES } from "./status-machine";
import type { OrderRecord, OrderStatus } from "./types";

const statusBody = object({ status: literal(...ORDER_STATUSES) });
const shipmentBody = object({ carrier: optional(literal(...(CARRIERS as CarrierId[]))) });
const trackingBody = object({ status: literal(...TRACKING_STATUSES), location: optional(string({ min: 1, max: 80 })) });

const adminRow = (r: OrderRecord) => ({
  id: r.orderId,
  createdAt: r.registeredAt,
  status: r.status,
  email: r.email,
  name: r.name,
  country: r.address.country,
  grandTotal: r.grandTotal,
  itemCount: r.itemCount,
});

function matches(r: OrderRecord, status: string | null, q: string): boolean {
  if (status && r.status !== status) return false;
  return !q || [r.orderId, r.email, r.name].some((field) => fold(field).includes(q));
}

export function registerFulfilmentAdminRoutes(router: Router, d: FulfilmentRouteDeps, shipments: Shipments): void {
  router.get("/api/admin/orders", (ctx) => {
    requireRole(ctx, "staff");
    const status = ctx.query.get("status") || null;
    if (status && !ORDER_STATUSES.includes(status as OrderStatus)) throw DomainError.invalid(`unknown status ${status}`);
    const q = fold(ctx.query.get("q")?.trim() ?? "");
    const rows = d.records.all().filter((r) => matches(r, status, q)).map(adminRow);
    return json(paginate(rows, pageRequest(ctx.query)));
  });

  router.post("/api/admin/orders/:id/status", async (ctx) => {
    requireRole(ctx, "staff");
    const { status } = await readBody(ctx, statusBody);
    return json(d.details(d.records.transition(ctx.params.id, status)));
  });

  router.post("/api/admin/orders/:id/shipments", async (ctx) => {
    requireRole(ctx, "staff");
    const { carrier } = await readBody(ctx, shipmentBody);
    return created(shipments.create(ctx.params.id, carrier));
  });

  router.post("/api/admin/shipments/:id/events", async (ctx) => {
    requireRole(ctx, "staff");
    const { status, location } = await readBody(ctx, trackingBody);
    return json(shipments.addEvent(ctx.params.id, status, location));
  });
}
