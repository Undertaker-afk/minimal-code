import type { Cents } from "../money";
import { describeAction } from "./actions";
import { subtotalThresholds } from "./conditions";
import type { CouponGrant, PromotionEngine } from "./engine";
import type { PromoContext } from "./types";

export interface Offer {
  id: string;
  title: string;
  description: string;
  savings: Cents;
}

export interface OffersResult {
  offers: Offer[];
  freeShipping: boolean;
  nextThreshold?: { amount: Cents; reward: string };
}

export function computeOffers(engine: PromotionEngine, ctx: PromoContext, coupons: CouponGrant[] = []): OffersResult {
  const applied = engine.evaluate(ctx, coupons);
  const offers = applied.map((a) => ({
    id: a.promotion.id,
    title: a.promotion.title,
    description: a.promotion.description || describeAction(a.promotion.action),
    savings: a.savings,
  }));
  const freeShipping = applied.some((a) => a.freeShipping);
  const nextThreshold = closestThreshold(engine, ctx, coupons, new Set(applied.map((a) => a.promotion.id)), freeShipping);
  return nextThreshold ? { offers, freeShipping, nextThreshold } : { offers, freeShipping };
}

/** "Spend €X more for …": the smallest subtotal increase that unlocks another promotion. */
function closestThreshold(
  engine: PromotionEngine,
  ctx: PromoContext,
  coupons: CouponGrant[],
  appliedIds: Set<string>,
  hasFreeShipping: boolean,
): OffersResult["nextThreshold"] {
  const couponIds = new Set(coupons.map((c) => c.promotionId));
  let best: { amount: Cents; reward: string } | undefined;
  for (const p of engine.list()) {
    if (appliedIds.has(p.id) || (p.requiresCoupon && !couponIds.has(p.id))) continue;
    if (p.action.type === "free_shipping" && hasFreeShipping) continue;
    for (const t of subtotalThresholds(p.condition)) {
      if (t <= ctx.subtotal || !engine.qualifies(p, { ...ctx, subtotal: t })) continue;
      const amount = t - ctx.subtotal;
      if (!best || amount < best.amount) best = { amount, reward: describeAction(p.action) };
    }
  }
  return best;
}
