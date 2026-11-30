import { readBody } from "../http/body";
import { json, created } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { boolean, int, object, optional, string } from "../util/schema";
import type { SubscriptionService } from "./service";
import type { Plan } from "./types";

const createPlanSchema = object({
  code: string({ min: 2, max: 64 }),
  name: string({ min: 1, max: 160 }),
  description: optional(string({ max: 500 })),
  price: int({ min: 1 }),
  interval: string({ min: 1, max: 16 }),
  trialDays: optional(int({ min: 0, max: 365 })),
  active: optional(boolean()),
});

const subscribeSchema = object({
  customerId: string({ min: 1, max: 120 }),
  planId: string({ min: 1, max: 120 }),
  quantity: optional(int({ min: 1, max: 10_000 })),
  startAt: optional(string({ min: 1, max: 40 })),
  trial: optional(boolean()),
});

const changePlanSchema = object({
  planId: string({ min: 1, max: 120 }),
});

const cancelSchema = object({
  atPeriodEnd: optional(boolean()),
});

function asInterval(value: string): Plan["interval"] {
  const v = value.toLowerCase();
  if (v === "weekly" || v === "monthly" || v === "quarterly" || v === "yearly") return v;
  throw DomainError.invalid("interval must be weekly, monthly, quarterly, or yearly");
}

export function registerSubscriptionRoutes(router: Router, service: SubscriptionService): void {
  router.post("/api/subscriptions/plans", async (ctx) => {
    const body = await readBody(ctx, createPlanSchema);
    const plan = service.createPlan({
      code: body.code,
      name: body.name,
      description: body.description,
      price: body.price,
      interval: asInterval(body.interval),
      trialDays: body.trialDays,
      active: body.active,
    });
    return created({ plan }, `/api/subscriptions/plans/${plan.id}`);
  });

  router.get("/api/subscriptions/plans", (ctx) => {
    const activeOnly = ctx.query.get("active") === "true";
    return json({ items: service.listPlans(activeOnly) });
  });

  router.get("/api/subscriptions/plans/:id", (ctx) => {
    return json({ plan: service.getPlan(ctx.params.id) });
  });

  router.post("/api/subscriptions/subscribe", async (ctx) => {
    const body = await readBody(ctx, subscribeSchema);
    const sub = service.subscribe({
      customerId: body.customerId,
      planId: body.planId,
      quantity: body.quantity,
      startAt: body.startAt,
      trial: body.trial,
    });
    return created({ subscription: sub }, `/api/subscriptions/${sub.id}`);
  });

  router.get("/api/subscriptions/:id", (ctx) => {
    return json({ subscription: service.get(ctx.params.id) });
  });

  router.get("/api/subscriptions/customer/:customerId", (ctx) => {
    return json({ items: service.listByCustomer(ctx.params.customerId) });
  });

  router.post("/api/subscriptions/:id/cancel", async (ctx) => {
    const body = await readBody(ctx, cancelSchema);
    const sub = service.cancel(ctx.params.id, body.atPeriodEnd ?? true);
    return json({ subscription: sub });
  });

  router.post("/api/subscriptions/:id/pause", (ctx) => {
    return json({ subscription: service.pause(ctx.params.id) });
  });

  router.post("/api/subscriptions/:id/resume", (ctx) => {
    return json({ subscription: service.resume(ctx.params.id) });
  });

  router.post("/api/subscriptions/:id/change-plan", async (ctx) => {
    const body = await readBody(ctx, changePlanSchema);
    const sub = service.changePlan(ctx.params.id, body.planId);
    return json({ subscription: sub });
  });

  router.post("/api/subscriptions/:id/renew", (ctx) => {
    const result = service.renew(ctx.params.id);
    return json(result);
  });

  router.get("/api/subscriptions/:id/invoices", (ctx) => {
    return json({ items: service.listInvoices(ctx.params.id) });
  });
}
