import { lineTotal, type CartLine } from "../discounts";
import type { Cents } from "../money";
import { nowIso, type Platform } from "../platform/platform";
import { IdSequence } from "../util/ids";
import { validate, type Infer } from "../util/schema";
import { CouponBook } from "./coupons";
import { PromotionEngine } from "./engine";
import { computeOffers, type OffersResult } from "./offers";
import { createCodeResolver, type ResolvedCode } from "./resolve";
import type { CustomerContextPort, PromoContext, Promotion } from "./types";
import { UsageLedger } from "./usage";
import { promotionInputSchema } from "./validation";

export type PromotionInput = Infer<typeof promotionInputSchema>;

export interface CartQuery {
  lines: CartLine[];
  couponCodes?: string[];
  customerId?: string;
}

export interface FreeShippingInput extends CartQuery {
  goodsTotal: Cents;
  country: string;
}

export interface PromotionsService {
  engine: PromotionEngine;
  coupons: CouponBook;
  usage: UsageLedger;
  /** Validates untrusted input (admin API, seed) and adds the promotion. */
  createPromotion(input: unknown): Promotion;
  resolveCode(code: string, customerKey?: string): ResolvedCode;
  offers(q: CartQuery): OffersResult;
  isFreeShipping(input: FreeShippingInput): boolean;
}

export function createPromotionsService(p: Platform, customerContext?: CustomerContextPort): PromotionsService {
  const usage = new UsageLedger();
  const engine = new PromotionEngine((promo, ctx) => !usage.blockReason(promo, ctx.customerId));
  const coupons = new CouponBook(() => nowIso(p));
  const resolver = createCodeResolver(engine, coupons, usage, () => p.clock.now());
  const ids = new IdSequence("promo");

  function context(q: CartQuery): PromoContext {
    const customer = q.customerId ? customerContext?.(q.customerId) : undefined;
    return {
      lines: q.lines,
      subtotal: q.lines.reduce((sum, l) => sum + lineTotal(l), 0),
      now: p.clock.now(),
      customerId: q.customerId,
      segment: customer?.segment,
      orderCount: customer?.orderCount ?? 0,
    };
  }

  const grants = (q: CartQuery) =>
    resolver.usable(q.couponCodes ?? [], q.customerId).map(({ coupon, promotion }) => ({ promotionId: promotion.id, code: coupon.code }));

  p.bus.on("order.placed", (e) => {
    const customerKey = e.customerId ?? e.email.toLowerCase();
    for (const code of e.couponCodes) {
      const coupon = coupons.get(code);
      if (coupon) usage.record({ promotionId: coupon.promotionId, code: coupon.code, customerKey, orderId: e.orderId, at: e.at });
    }
  });

  return {
    engine,
    coupons,
    usage,
    createPromotion(input) {
      const v: PromotionInput = validate(promotionInputSchema, input, "promotion");
      return engine.add({ ...v, id: v.id ?? ids.take(), createdAt: nowIso(p) });
    },
    resolveCode: (code, customerKey) => resolver.resolve(code, customerKey),
    offers: (q) => computeOffers(engine, context(q), grants(q)),
    isFreeShipping: (input) => engine.evaluate(context(input), grants(input)).some((a) => a.freeShipping),
  };
}
