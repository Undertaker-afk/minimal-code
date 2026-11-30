import type { RouteContext } from "../http/context";
import { readBody } from "../http/body";
import { requireUser } from "../http/guards";
import { created, json, noContent } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { boolean, object, optional, string } from "../util/schema";
import type { CustomerService } from "./customer-service";

export const addressSchema = object({
  label: optional(string({ max: 40 })),
  name: string({ min: 1, max: 120 }),
  line1: string({ min: 1, max: 200 }),
  line2: optional(string({ max: 200 })),
  city: string({ min: 1, max: 100 }),
  postalCode: string({ min: 1, max: 16 }),
  country: string({ min: 2, max: 2 }),
  isDefault: optional(boolean()),
});

const accountPatch = object({
  name: optional(string({ min: 1, max: 120 })),
  phone: optional(string({ max: 32 })),
  marketingOptIn: optional(boolean()),
});

/** The signed-in caller's customer id; staff accounts without a customer profile get 403. */
function ownCustomerId(ctx: RouteContext): string {
  const principal = requireUser(ctx);
  if (!principal.customerId) throw new DomainError("forbidden", "this account has no customer profile");
  return principal.customerId;
}

export function registerAccountRoutes(router: Router, customers: CustomerService): void {
  router.get("/api/account/export", (ctx) => json(customers.export(ownCustomerId(ctx)), 200, {
    "content-disposition": 'attachment; filename="account-export.json"',
  }));

  router.get("/api/account/addresses", (ctx) => json(customers.listAddresses(ownCustomerId(ctx))));

  router.post("/api/account/addresses", async (ctx) => {
    const id = ownCustomerId(ctx);
    return created(customers.addAddress(id, await readBody(ctx, addressSchema)));
  });

  router.put("/api/account/addresses/:id", async (ctx) => {
    const id = ownCustomerId(ctx);
    return json(customers.updateAddress(id, ctx.params.id, await readBody(ctx, addressSchema)));
  });

  router.delete("/api/account/addresses/:id", (ctx) => {
    customers.removeAddress(ownCustomerId(ctx), ctx.params.id);
    return noContent();
  });

  router.get("/api/account", (ctx) => {
    const id = ownCustomerId(ctx);
    return json({ ...customers.require(id), segment: customers.segmentOf(id) });
  });

  router.patch("/api/account", async (ctx) => {
    const id = ownCustomerId(ctx);
    return json(customers.update(id, await readBody(ctx, accountPatch)));
  });

  router.delete("/api/account", (ctx) => {
    customers.erase(ownCustomerId(ctx));
    return noContent();
  });
}
