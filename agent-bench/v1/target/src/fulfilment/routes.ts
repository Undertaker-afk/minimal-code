import { readJson } from "../http/body";
import { requireUser } from "../http/guards";
import { created, json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { DomainError } from "../util/result";
import { listByCustomer } from "./customer-orders";
import type { OrderRecords } from "./order-records";
import { registerOrder } from "./register-order";
import type { FulfilmentPorts, OrderDetails, OrderRecord } from "./types";

export interface FulfilmentRouteDeps {
  p: Platform;
  ports: FulfilmentPorts;
  records: OrderRecords;
  details(r: OrderRecord): OrderDetails;
}

export function registerFulfilmentRoutes(router: Router, d: FulfilmentRouteDeps): void {
  router.post("/api/orders/:id/fulfilment", async (ctx) => {
    const record = registerOrder(d.p, d.ports, d.records, ctx.params.id, await readJson(ctx), ctx.principal?.customerId);
    return created(d.details(record), `/api/orders/${record.orderId}/details`);
  });

  router.get("/api/orders/:id/details", (ctx) => json(d.details(d.records.require(ctx.params.id))));

  router.get("/api/account/orders", (ctx) => {
    const user = requireUser(ctx);
    if (!user.customerId) throw new DomainError("forbidden", "no customer account linked to this user");
    return json(listByCustomer(d.records, user.customerId));
  });
}
