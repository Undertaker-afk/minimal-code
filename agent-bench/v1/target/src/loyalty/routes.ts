import { readBody } from "../http/body";
import { json, created } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { array, boolean, int, object, optional, string } from "../util/schema";
import type { LoyaltyService } from "./service";
import type { EarnRequest, RedeemRequest } from "./types";

const enrollSchema = object({
  customerId: string(),
  email: optional(string()),
});

const earnLineSchema = object({
  sku: string(),
  category: optional(string()),
  unitPrice: int({ min: 1 }),
  qty: int({ min: 1 }),
});

const earnSchema = object({
  customerId: string(),
  orderId: optional(string()),
  lines: array(earnLineSchema),
  at: optional(string()),
});

const redeemSchema = object({
  customerId: string(),
  orderId: optional(string()),
  points: int({ min: 1 }),
  reason: optional(string()),
});

const adjustSchema = object({
  delta: int(),
  reason: optional(string()),
  note: optional(string()),
});

const ruleSchema = object({
  name: string(),
  kind: string(),
  pointsPerEur: optional(int({ min: 0 })),
  multiplier: optional(int({ min: 0 })),
  bonusPoints: optional(int({ min: 0 })),
  category: optional(string()),
  sku: optional(string()),
  minSubtotal: optional(int({ min: 0 })),
  active: optional(boolean()),
  startsAt: optional(string()),
  endsAt: optional(string()),
  priority: optional(int()),
});

const campaignSchema = object({
  name: string(),
  kind: optional(string()),
  multiplier: optional(int({ min: 0 })),
  bonusPoints: optional(int({ min: 0 })),
  bonusPointsPerEur: optional(int({ min: 0 })),
  minSubtotal: optional(int({ min: 0 })),
  startsAt: optional(string()),
  endsAt: optional(string()),
  active: optional(boolean()),
  category: optional(string()),
  sku: optional(string()),
});

export function registerLoyaltyRoutes(router: Router, service: LoyaltyService): void {
  router.post("/api/loyalty/enroll", async (ctx) => {
    const body = await readBody(ctx, enrollSchema);
    return created({ account: service.enroll(body.customerId, body.email) });
  });

  router.get("/api/loyalty/accounts/:customerId", (ctx) => {
    return json({ account: service.getByCustomer(ctx.params.customerId) });
  });

  router.get("/api/loyalty/accounts/:customerId/summary", (ctx) => {
    return json(service.summary(ctx.params.customerId));
  });

  router.get("/api/loyalty/accounts/:customerId/ledger", (ctx) => {
    return json({ entries: service.listLedger(ctx.params.customerId) });
  });

  router.post("/api/loyalty/earn", async (ctx) => {
    const body = await readBody(ctx, earnSchema);
    const result = service.earn(body as unknown as EarnRequest);
    return json(result);
  });

  router.post("/api/loyalty/redeem", async (ctx) => {
    const body = await readBody(ctx, redeemSchema);
    const result = service.redeem(body as unknown as RedeemRequest);
    return json(result);
  });

  router.post("/api/loyalty/burn", async (ctx) => {
    const body = await readBody(ctx, redeemSchema);
    const result = service.burn(body as unknown as RedeemRequest);
    return json(result);
  });

  router.post("/api/loyalty/accounts/:customerId/adjust", async (ctx) => {
    const body = await readBody(ctx, adjustSchema);
    const account = service.adjust(ctx.params.customerId, body.delta, body.reason, body.note);
    return json({ account });
  });

  router.post("/api/loyalty/rules", async (ctx) => {
    const body = await readBody(ctx, ruleSchema);
    const rule = service.addEarnRule(body as any);
    return created({ rule });
  });

  router.get("/api/loyalty/rules", () => {
    return json({ items: service.listEarnRules() });
  });

  router.post("/api/loyalty/campaigns", async (ctx) => {
    const body = await readBody(ctx, campaignSchema);
    const campaign = service.createCampaign(body);
    return created({ campaign });
  });

  router.get("/api/loyalty/campaigns", () => {
    return json({ items: service.listCampaigns() });
  });

  router.get("/api/loyalty/campaigns/:id", (ctx) => {
    return json({ campaign: service.getCampaign(ctx.params.id) });
  });
}
