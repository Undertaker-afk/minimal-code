import type { CartLine } from "../discounts";
import type { RouteContext } from "../http/context";
import { readBody } from "../http/body";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import type { PromotionsService } from "./service";
import { offersRequestSchema } from "./validation";

/** Public promotion routes: code lookup and cart offers. */
export function registerPromotionRoutes(router: Router, svc: PromotionsService): void {
  router.get("/api/promotions/codes/:code", (ctx) => {
    const { promotionId: _id, ...resolved } = svc.resolveCode(ctx.params.code, ctx.principal?.customerId);
    return json(resolved);
  });

  router.post("/api/promotions/offers", async (ctx) => {
    const body = await readBody(ctx, offersRequestSchema);
    const lines = cartLines(ctx, body.lines);
    return json(svc.offers({ lines, couponCodes: body.couponCodes, customerId: ctx.principal?.customerId }));
  });
}

function cartLines(ctx: RouteContext, items: { sku: string; qty: number }[]): CartLine[] {
  return items.map(({ sku, qty }, i) => {
    const product = ctx.deps.catalog.get(sku);
    if (!product) throw DomainError.invalid(`unknown product: ${sku}`, [{ path: `lines[${i}].sku`, message: "unknown product" }]);
    return { sku, category: product.category, unitPrice: product.price, qty };
  });
}
