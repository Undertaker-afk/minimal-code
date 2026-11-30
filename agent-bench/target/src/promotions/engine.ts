import { DomainError } from "../util/result";
import { actionSavings } from "./actions";
import { evaluateCondition } from "./conditions";
import { isWithinSchedule } from "./schedule";
import type { AppliedPromotion, PromoContext, Promotion } from "./types";

export interface CouponGrant {
  promotionId: string;
  code: string;
}

/**
 * Holds promotions and decides which apply to a cart. All applicable stackable promotions
 * apply; of the non-stackable goods discounts only the single best (highest savings, then
 * priority). Free shipping concerns a different amount, so it never competes with goods discounts.
 */
export class PromotionEngine {
  private promotions = new Map<string, Promotion>();

  constructor(private readonly isAvailable: (p: Promotion, ctx: PromoContext) => boolean = () => true) {}

  add(p: Promotion): Promotion {
    if (this.promotions.has(p.id)) throw DomainError.conflict(`promotion already exists: ${p.id}`);
    this.promotions.set(p.id, p);
    return p;
  }

  get(id: string): Promotion | undefined {
    return this.promotions.get(id);
  }

  require(id: string): Promotion {
    const p = this.promotions.get(id);
    if (!p) throw DomainError.notFound("promotion", id);
    return p;
  }

  list(): Promotion[] {
    return [...this.promotions.values()].sort((a, b) => b.priority - a.priority || a.id.localeCompare(b.id));
  }

  setActive(id: string, active: boolean): Promotion {
    const p = { ...this.require(id), active };
    this.promotions.set(id, p);
    return p;
  }

  /** Active, in schedule, conditions met and not exhausted. */
  qualifies(p: Promotion, ctx: PromoContext): boolean {
    return p.active && isWithinSchedule(p.schedule, ctx.now) && evaluateCondition(p.condition, ctx) && this.isAvailable(p, ctx);
  }

  evaluate(ctx: PromoContext, coupons: CouponGrant[] = []): AppliedPromotion[] {
    const codeFor = new Map(coupons.map((c) => [c.promotionId, c.code]));
    const candidates = this.list()
      .filter((p) => (!p.requiresCoupon || codeFor.has(p.id)) && this.qualifies(p, ctx))
      .map((p) => ({ promotion: p, savings: actionSavings(p.action, ctx), freeShipping: p.action.type === "free_shipping", code: codeFor.get(p.id) }));
    const competes = (c: AppliedPromotion) => !c.promotion.stackable && !c.freeShipping;
    const stackable = candidates.filter((c) => !competes(c));
    const best = candidates
      .filter(competes)
      .sort((a, b) => b.savings - a.savings || b.promotion.priority - a.promotion.priority)[0];
    const applied = best ? [...stackable, best] : stackable;
    return capSavings(applied, ctx.subtotal);
  }
}

/** Applies savings in priority order so the combined discount never exceeds the subtotal. */
function capSavings(applied: AppliedPromotion[], subtotal: number): AppliedPromotion[] {
  let left = subtotal;
  return applied
    .sort((a, b) => b.promotion.priority - a.promotion.priority)
    .map((a) => {
      const savings = Math.min(a.savings, left);
      left -= savings;
      return { ...a, savings };
    });
}
