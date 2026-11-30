import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { PickupRequest, PickupSchedule } from "./types";
import { DomainError } from "../util/result";
import { array, int, object, optional, string } from "../util/schema";
import { readBody } from "../http/body";
import { json } from "../http/respond";
import { PickupScheduler, validateSlot, slotWindow, scheduleDay, DEFAULT_CAPACITIES } from "./scheduler";

export type { PickupRequest, PickupSchedule, PickupSlot, PickupSlotAvailability } from "./types";
export { PickupScheduler, validateSlot, slotWindow, scheduleDay, DEFAULT_CAPACITIES } from "./scheduler";
export { PickupPointStore, type PickupPoint } from "./points";
export { DEFAULT_CUTOFFS, cutoffFor, isBeforeCutoff, nextAvailableDay, slotLabel, type CutoffRule } from "./windows";

export interface PickupModule {
  name: string;
  scheduler: PickupScheduler;
  register(router: Router): void;
}

export function createPickupModule(p: Platform): PickupModule {
  const scheduler = new PickupScheduler(() => p.clock.now());
  return {
    name: "pickup",
    scheduler,
    register(router) {
      registerPickupRoutes(router, scheduler);
    },
  };
}

export function registerPickupRoutes(router: Router, scheduler: PickupScheduler): void {
  router.post("/api/pickup/schedule", async (ctx) => {
    try {
      const input = await readBody(ctx, object({
        address: object({ line1: string({ min: 1 }), city: string({ min: 1 }), postalCode: string({ min: 1 }), country: string({ min: 2, max: 2 }) }),
        preferredSlot: string(),
        items: array(object({ sku: string(), qty: int({ min: 1 }) }), { min: 1, max: 50 }),
        carrier: string({ min: 1 }),
        notes: optional(string({ max: 500 })),
      }));
      const rec = scheduler.schedule(input as PickupRequest);
      return json(rec, 201);
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });

  router.get("/api/pickup", () => json(scheduler.list()));

  router.get("/api/pickup/:id", (ctx) => {
    try { return json(scheduler.get(ctx.params.id)); }
    catch (e) { if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400); throw e; }
  });

  router.post("/api/pickup/:id/confirm", (ctx) => {
    try { return json(scheduler.confirm(ctx.params.id)); }
    catch (e) { if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400); throw e; }
  });

  router.post("/api/pickup/:id/cancel", (ctx) => {
    try { return json(scheduler.cancel(ctx.params.id)); }
    catch (e) { if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400); throw e; }
  });

  router.post("/api/pickup/:id/complete", async (ctx) => {
    try {
      const body = await readBody(ctx, object({ trackingNumber: optional(string({ max: 64 })) }));
      return json(scheduler.complete(ctx.params.id, body.trackingNumber));
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400);
      throw e;
    }
  });
}