import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { DeliveryRoute } from "./types";
import { DomainError } from "../util/result";
import { array, object, optional, string } from "../util/schema";
import { readBody } from "../http/body";
import { json } from "../http/respond";
import { RoutePlanner, zoneForCountry, estimateArrival, groupByZone, transitDays } from "./planner";

export type { DeliveryRoute, RouteStop } from "./types";
export { RoutePlanner, zoneForCountry, estimateArrival, groupByZone, transitDays } from "./planner";
export { nearestNeighborOrder, resequenceStops } from "./optimize";
export { DEFAULT_POLICIES, policyFor, promisedDate, assertPromisedDateFeasible, type CutoffPolicy } from "./cutoffs";

export interface RoutingModule {
  name: string;
  planner: RoutePlanner;
  register(router: Router): void;
}

export function createRoutingModule(p: Platform): RoutingModule {
  const planner = new RoutePlanner(() => p.clock.now());
  return {
    name: "routing",
    planner,
    register(router) {
      registerRoutingRoutes(router, planner);
    },
  };
}

export function registerRoutingRoutes(router: Router, planner: RoutePlanner): void {
  router.post("/api/routing/plan", async (ctx) => {
    try {
      const input = await readBody(ctx, object({
        orders: array(object({
          orderId: string({ min: 1 }),
          country: string({ min: 2, max: 2 }),
          city: string({ min: 1 }),
          postalCode: optional(string()),
          line1: optional(string()),
        }), { min: 1, max: 200 }),
        promisedDate: optional(string()),
      }));
      return json(planner.plan(input.orders, input.promisedDate), 201);
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });

  router.get("/api/routing/routes", () => json(planner.list()));

  router.get("/api/routing/routes/:id", (ctx) => {
    try { return json(planner.get(ctx.params.id)); }
    catch (e) { if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400); throw e; }
  });

  router.post("/api/routing/routes/:id/start", (ctx) => {
    try { return json(planner.start(ctx.params.id)); }
    catch (e) { if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400); throw e; }
  });

  router.post("/api/routing/routes/:id/complete", (ctx) => {
    try { return json(planner.complete(ctx.params.id)); }
    catch (e) { if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400); throw e; }
  });
}