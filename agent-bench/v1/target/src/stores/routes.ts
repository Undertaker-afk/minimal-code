import { readBody } from "../http/body";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { int, optional, string, object, withDefault, array } from "../util/schema";
import type { RouteContext } from "../http/context";
import { DomainError } from "../util/result";
import type { StoreRecord, StoreInventoryView, StoreService } from "./store-service";

const storeIdSchema = string({ min: 1, max: 64 });

/** Query: get stock availability across stores for a SKU. */
const inventoryQuerySchema = object({
  sku: string({ min: 1, max: 40 }),
});

/** Body: set inventory for a SKU across stores. */
const inventoryViewSchema = object({
  storeId: storeIdSchema,
  onHand: int({ min: 0 }),
  reserved: int({ min: 0 }),
  available: int({ min: 0 }),
});

const setInventorySchema = object({
  sku: string({ min: 1, max: 40 }),
  views: array(inventoryViewSchema, { max: 100 }),
});

const scheduleSchema = object({
  timezone: string({ min: 3, max: 64 }),
  openingHours: array(object({
    dayOfWeek: int({ min: 0, max: 6 }),
    opens: string({ pattern: /^([01]\d|2[0-3]):([0-5]\d)$/ }),
    closes: string({ pattern: /^([01]\d|2[0-3]):([0-5]\d)$/ }),
  }), { max: 7 }),
  holidays: optional(array(string({ pattern: /^\d{4}-\d{2}-\d{2}$/ }), { max: 366 })),
});

const createStoreSchema = object({
  name: string({ min: 1, max: 128 }),
  address: string({ min: 1, max: 256 }),
  schedule: scheduleSchema,
});

export function registerStoreRoutes(router: Router, store: StoreService, p: Platform): void {
  // GET /api/stores - list all stores
  router.get("/api/stores", async (ctx) => {
    return json(store.list());
  });

  // GET /api/stores/:id - get a specific store
  router.get("/api/stores/:id", async (ctx) => {
    const id = ctx.params.id;
    return json(store.get(id));
  });

  // GET /api/stores/:id/inventory - inventory view for a SKU
  router.get("/api/stores/:id/inventory", async (ctx) => {
    const sku = ctx.query.get("sku") ?? "";
    return json(store.inventoryAt(ctx.params.id, sku));
  });

  // PUT /api/stores/:id/inventory - set inventory for a SKU across stores
  router.put("/api/stores/:id/inventory", async (ctx) => {
    const body = await readBody(ctx, setInventorySchema);
    store.setInventory(body.views.map((v) => ({ ...v, sku: body.sku })));
    return json({ ok: true });
  });

  // GET /api/stores/:id/open - is store open now?
  router.get("/api/stores/:id/open", async (ctx) => {
    const isOpen = store.isOpenAt(ctx.params.id);
    return json({ isOpen, at: p.clock.now().toISOString() });
  });

  // POST /api/stores - create a new store
  router.post("/api/stores", async (ctx) => {
    const body = await readBody(ctx, createStoreSchema);
    const record = store.create({
      name: body.name,
      address: body.address,
      schedule: {
        timezone: body.schedule.timezone,
        openingHours: body.schedule.openingHours,
        holidays: new Set(body.schedule.holidays ?? []),
      },
    });
    return json(record, 201);
  });
}