import type { Discount } from "../discounts";
import { DomainError } from "../util/result";
import type { CouponBook, Coupon } from "./coupons";
import type { PromotionEngine } from "./engine";
import { hasEnded, isWithinSchedule } from "./schedule";
import type { Promotion } from "./types";
import type { UsageLedger } from "./usage";

export type ResolvedCode =
  | { code: string; title: string; discount: Discount; promotionId: string }
  | { code: string; title: string; freeShipping: true; promotionId: string };

export interface CodeResolver {
  /** Resolves a code or throws DomainError not_found explaining why it can't be used. */
  resolve(code: string, customerKey?: string): ResolvedCode;
  /** Valid coupons among `codes`; invalid ones are skipped silently. */
  usable(codes: string[], customerKey?: string): { coupon: Coupon; promotion: Promotion }[];
}

export function createCodeResolver(engine: PromotionEngine, coupons: CouponBook, ledger: UsageLedger, now: () => Date): CodeResolver {
  function check(code: string, customerKey?: string): { coupon: Coupon; promotion: Promotion } {
    const coupon = coupons.get(code);
    const promotion = coupon && engine.get(coupon.promotionId);
    if (!coupon || !promotion) throw new DomainError("not_found", `unknown code: ${code}`);
    const at = now();
    if (!promotion.active) throw new DomainError("not_found", `code is not active: ${coupon.code}`);
    if (hasEnded(promotion.schedule, at)) throw new DomainError("not_found", `code has expired: ${coupon.code}`);
    if (!isWithinSchedule(promotion.schedule, at)) throw new DomainError("not_found", `code is not valid at this time: ${coupon.code}`);
    const blocked = ledger.blockReason(promotion, customerKey, coupon);
    if (blocked) throw new DomainError("not_found", `${blocked}: ${coupon.code}`);
    return { coupon, promotion };
  }

  return {
    resolve(code, customerKey) {
      const { coupon, promotion } = check(code, customerKey);
      const base = { code: coupon.code, title: promotion.title, promotionId: promotion.id };
      const a = promotion.action;
      switch (a.type) {
        case "free_shipping":
          return { ...base, freeShipping: true };
        case "percent_off":
          return { ...base, discount: { kind: "percentage", code: coupon.code, percent: a.percent, ...(a.category ? { category: a.category } : {}) } };
        case "amount_off": {
          // Core fixed discounts apply when subtotal > minSubtotal; promotions use subtotal >= amount.
          const min = promotion.condition?.type === "min_subtotal" ? { minSubtotal: promotion.condition.amount - 1 } : {};
          return { ...base, discount: { kind: "fixed", code: coupon.code, amount: a.amount, ...min } };
        }
      }
    },
    usable(codes, customerKey) {
      const out: { coupon: Coupon; promotion: Promotion }[] = [];
      for (const code of codes) {
        try {
          out.push(check(code, customerKey));
        } catch (e) {
          if (!(e instanceof DomainError)) throw e;
        }
      }
      return out;
    },
  };
}
