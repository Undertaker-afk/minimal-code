import { readBody } from "../http/body";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { optional, int, number, string, boolean, object, withDefault, array } from "../util/schema";
import type { RouteContext } from "../http/context";
import type {
  ScheduledPriceChange,
  PriceApproval,
  CompetitorSnapshot,
  PricingPolicyRule,
  PricingOpsService,
} from "./pricing-ops-service";
import { ScheduledPriceChangeNotFoundError, PricingValidationError } from "./pricing-ops-service";

const skuSchema = string({ min: 1, max: 40 });
const reasonSchema = string({ min: 3, max: 200 });
const priceCentsSchema = int({ min: 0 });
const dateSchema = string({ pattern: /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/ });

/** Body: create a new scheduled price change. */
const createPriceChangeSchema = object({
  sku: skuSchema,
  newPrice: priceCentsSchema,
  effectiveAt: dateSchema,
  expiresAt: optional(string({ pattern: /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/ })),
  reason: reasonSchema,
});

/** Body: approve/reject an existing change. */
const changeStatusSchema = object({
  approved: boolean(),
  reason: optional(reasonSchema),
});

/** Body: record a competitor snapshot. */
const competitorSnapshotSchema = object({
  sku: skuSchema,
  competitor: string({ min: 1, max: 32 }),
  price: priceCentsSchema,
  sourceUrl: optional(string({ min: 1, max: 500 })),
});

/** Body: set a pricing policy rule. */
const setPolicySchema = object({
  ruleId: string({ min: 1, max: 32 }),
  name: string({ min: 1, max: 128 }),
  conditions: object({
    minQty: optional(int({ min: 0, max: 10_000 })),
    maxQty: optional(int({ min: 0, max: 10_000 })),
    minAmount: optional(priceCentsSchema),
    maxAmount: optional(priceCentsSchema),
    category: optional(string({ min: 1, max: 64 })),
    competitor: optional(string({ min: 1, max: 32 })),
  }),
  actions: object({
    type: string({ min: 1, max: 16 }),
    value: priceCentsSchema,
  }),
  active: withDefault(boolean(), true),
});

/** Body: apply policy to a price. */
const applyPolicySchema = object({
  sku: skuSchema,
  basePrice: priceCentsSchema,
  qty: optional(int({ min: 0, max: 10_000 })),
  amount: optional(priceCentsSchema),
});

export function registerPricingOpsRoutes(router: Router, pricing: PricingOpsService, p: Platform): void {
  // POST /api/pricing-ops/price-changes - create a new scheduled price change
  router.post("/api/pricing-ops/price-changes", async (ctx) => {
    const body = await readBody(ctx, createPriceChangeSchema);
    const change = pricing.createPriceChange({
      sku: body.sku,
      newPrice: body.newPrice,
      effectiveAt: new Date(body.effectiveAt),
      expiresAt: body.expiresAt ? new Date(body.expiresAt) : undefined,
      reason: body.reason,
    });
    return json(change, 201);
  });

  // GET /api/pricing-ops/price-changes - list all price changes
  router.get("/api/pricing-ops/price-changes", async (ctx) => {
    return json(pricing.getPendingPriceChanges());
  });

  // GET /api/pricing-ops/price-changes/:id - get a specific change
  router.get("/api/pricing-ops/price-changes/:id", async (ctx) => {
    const change = pricing.getPriceChange(ctx.params.id);
    if (!change) throw new ScheduledPriceChangeNotFoundError(ctx.params.id);
    return json(change);
  });

  // POST /api/pricing-ops/price-changes/:id/approve - approve a price change
  router.post("/api/pricing-ops/price-changes/:id/approve", async (ctx) => {
    const body = await readBody(ctx, changeStatusSchema);
    const change = pricing.approvePriceChange(ctx.params.id, ctx.principal?.userId ?? "system");
    return json(change);
  });

  // POST /api/pricing-ops/price-changes/:id/reject - reject a price change
  router.post("/api/pricing-ops/price-changes/:id/reject", async (ctx) => {
    const body = await readBody(ctx, changeStatusSchema);
    const change = pricing.rejectPriceChange(ctx.params.id, body.reason);
    return json(change);
  });

  // POST /api/pricing-ops/price-changes/:id/apply - apply an approved price change
  router.post("/api/pricing-ops/price-changes/:id/apply", async (ctx) => {
    const change = pricing.applyPriceChange(ctx.params.id);
    return json(change);
  });

  // POST /api/pricing-ops/price-snapshots - record a competitor price snapshot
  router.post("/api/pricing-ops/price-snapshots", async (ctx) => {
    const body = await readBody(ctx, competitorSnapshotSchema);
    const snapshot = pricing.recordCompetitorSnapshot({
      sku: body.sku,
      competitor: body.competitor,
      price: body.price,
      sourceUrl: body.sourceUrl,
    });
    return json(snapshot, 201);
  });

  // GET /api/pricing-ops/price-snapshots/:sku - get competitor snapshots for SKU
  router.get("/api/pricing-ops/price-snapshots/:sku", async (ctx) => {
    return json(pricing.getCompetitorSnapshots(ctx.params.sku));
  });

  // POST /api/pricing-ops/policies - set a pricing policy rule
  router.post("/api/pricing-ops/policies", async (ctx) => {
    const body = await readBody(ctx, setPolicySchema);
    const ruleId = pricing.setPolicy({
      id: body.ruleId,
      name: body.name,
      conditions: {
        minQty: body.conditions.minQty ?? undefined,
        maxQty: body.conditions.maxQty ?? undefined,
        minAmount: body.conditions.minAmount ?? undefined,
        maxAmount: body.conditions.maxAmount ?? undefined,
        category: body.conditions.category ?? undefined,
        competitor: body.conditions.competitor ?? undefined,
      },
      actions: {
        type: body.actions.type as "percentage" | "fixed",
        value: body.actions.value,
      },
      active: body.active,
    });
    return json({ ruleId, ok: true });
  });

  // GET /api/pricing-ops/policies - get all policy rules
  router.get("/api/pricing-ops/policies", async (ctx) => {
    return json(pricing.getActivePolicies());
  });

  // GET /api/pricing-ops/policies/:ruleId - get a specific policy
  router.get("/api/pricing-ops/policies/:ruleId", async (ctx) => {
    const policy = pricing.getPolicy(ctx.params.ruleId);
    if (!policy) throw new PricingValidationError([{ path: "ruleId", message: `policy not found: ${ctx.params.ruleId}` }]);
    return json(policy);
  });

  // POST /api/pricing-ops/policies/:ruleId/apply - apply policy to a price
  router.post("/api/pricing-ops/policies/:ruleId/apply", async (ctx) => {
    const body = await readBody(ctx, applyPolicySchema);
    const adjusted = pricing.applyPolicy(body.sku, body.basePrice, body.qty, body.amount);
    return json({ adjustedPrice: adjusted });
  });
}