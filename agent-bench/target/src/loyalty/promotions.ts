import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import type { LoyaltyTier } from "./types";

export type PromoKind = "points_multiplier" | "flat_bonus" | "tier_boost" | "redeem_discount";

export interface LoyaltyPromotion {
  id: string;
  name: string;
  kind: PromoKind;
  active: boolean;
  startsAt?: string;
  endsAt?: string;
  minTier?: LoyaltyTier;
  multiplier?: number;
  bonusPoints?: number;
  redeemDiscountPercent?: number;
  maxRedemptions?: number;
  redemptions: number;
}

export interface PromoEvaluation {
  promotionId: string;
  applied: boolean;
  reason: string;
  bonusPoints: number;
  discountPercent: number;
}

export function isPromoActive(promo: LoyaltyPromotion, at: string, tier: LoyaltyTier): boolean {
  if (!promo.active) return false;
  if (promo.startsAt && at < promo.startsAt) return false;
  if (promo.endsAt && at > promo.endsAt) return false;
  if (promo.minTier && tierRank(tier) < tierRank(promo.minTier)) return false;
  if (promo.maxRedemptions !== undefined && promo.redemptions >= promo.maxRedemptions) return false;
  return true;
}

function tierRank(tier: LoyaltyTier): number {
  return ["bronze", "silver", "gold", "platinum"].indexOf(tier);
}

export function evaluatePromotion(promo: LoyaltyPromotion, basePoints: number, at: string, tier: LoyaltyTier): PromoEvaluation {
  if (!isPromoActive(promo, at, tier)) {
    return { promotionId: promo.id, applied: false, reason: "not active", bonusPoints: 0, discountPercent: 0 };
  }
  if (promo.kind === "points_multiplier") {
    const mult = promo.multiplier ?? 1;
    const bonus = Math.max(0, Math.round(basePoints * (mult - 1)));
    return { promotionId: promo.id, applied: bonus > 0, reason: `multiplier x${mult}`, bonusPoints: bonus, discountPercent: 0 };
  }
  if (promo.kind === "flat_bonus") {
    const bonus = promo.bonusPoints ?? 0;
    return { promotionId: promo.id, applied: bonus > 0, reason: "flat bonus", bonusPoints: bonus, discountPercent: 0 };
  }
  if (promo.kind === "redeem_discount") {
    const pct = promo.redeemDiscountPercent ?? 0;
    return { promotionId: promo.id, applied: pct > 0, reason: "redeem discount", bonusPoints: 0, discountPercent: pct };
  }
  if (promo.kind === "tier_boost") {
    const bonus = promo.bonusPoints ?? 0;
    return { promotionId: promo.id, applied: bonus > 0, reason: "tier boost", bonusPoints: bonus, discountPercent: 0 };
  }
  return { promotionId: promo.id, applied: false, reason: "unknown kind", bonusPoints: 0, discountPercent: 0 };
}

export function applyPromotions(promos: LoyaltyPromotion[], basePoints: number, at: string, tier: LoyaltyTier): { bonusPoints: number; evaluations: PromoEvaluation[] } {
  let bonusPoints = 0;
  const evaluations: PromoEvaluation[] = [];
  for (const p of promos) {
    const ev = evaluatePromotion(p, basePoints, at, tier);
    evaluations.push(ev);
    if (ev.applied) bonusPoints += ev.bonusPoints;
  }
  return { bonusPoints, evaluations };
}

export function createPromotion(input: Partial<LoyaltyPromotion> & { name: string; kind: PromoKind }): LoyaltyPromotion {
  if (!input.name.trim()) throw DomainError.invalid("promotion name is required");
  return {
    id: input.id ?? `promo_${Date.now()}`,
    name: input.name.trim(),
    kind: input.kind,
    active: input.active ?? true,
    startsAt: input.startsAt,
    endsAt: input.endsAt,
    minTier: input.minTier,
    multiplier: input.multiplier,
    bonusPoints: input.bonusPoints,
    redeemDiscountPercent: input.redeemDiscountPercent,
    maxRedemptions: input.maxRedemptions,
    redemptions: input.redemptions ?? 0,
  };
}
