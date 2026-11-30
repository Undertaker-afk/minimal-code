import { readBody, readJson } from "../http/body";
import { requireRole } from "../http/guards";
import { created, json } from "../http/respond";
import type { Router } from "../http/router";
import type { PromotionsService } from "./service";
import { activeSchema, couponBatchSchema } from "./validation";

/** Staff routes for managing promotions and coupon batches. */
export function registerPromotionAdminRoutes(router: Router, svc: PromotionsService): void {
  const withUsage = (id: string) => ({
    ...svc.engine.require(id),
    redemptions: svc.usage.countFor(id),
    coupons: svc.coupons.forPromotion(id).length,
  });

  router.get("/api/admin/promotions", (ctx) => {
    requireRole(ctx, "staff");
    return json({ promotions: svc.engine.list().map((p) => withUsage(p.id)) });
  });

  router.post("/api/admin/promotions", async (ctx) => {
    requireRole(ctx, "staff");
    const promo = svc.createPromotion(await readJson(ctx));
    return created(withUsage(promo.id), `/api/admin/promotions/${promo.id}`);
  });

  router.patch("/api/admin/promotions/:id", async (ctx) => {
    requireRole(ctx, "staff");
    const { active } = await readBody(ctx, activeSchema);
    svc.engine.setActive(ctx.params.id, active);
    return json(withUsage(ctx.params.id));
  });

  router.post("/api/admin/promotions/:id/coupons", async (ctx) => {
    requireRole(ctx, "staff");
    const promo = svc.engine.require(ctx.params.id);
    const { count, prefix } = await readBody(ctx, couponBatchSchema);
    const codes = svc.coupons.createBatch(promo.id, count, prefix).map((c) => c.code);
    return created({ promotionId: promo.id, codes });
  });
}
