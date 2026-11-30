import type { LoyaltyTier, TierThreshold, TierWindow } from "./types";

export const TIER_ORDER: readonly LoyaltyTier[] = ["bronze", "silver", "gold", "platinum"];

export const TIER_THRESHOLDS: readonly TierThreshold[] = [
  { tier: "bronze", minQualifyingPoints: 0 },
  { tier: "silver", minQualifyingPoints: 1_000 },
  { tier: "gold", minQualifyingPoints: 5_000 },
  { tier: "platinum", minQualifyingPoints: 10_000 },
];

export function tierRank(tier: LoyaltyTier): number {
  return TIER_ORDER.indexOf(tier);
}

export function tierFromPoints(qualifyingPoints: number): LoyaltyTier {
  let tier: LoyaltyTier = "bronze";
  for (const t of TIER_THRESHOLDS) {
    if (qualifyingPoints >= t.minQualifyingPoints) tier = t.tier;
  }
  return tier;
}

export function nextTier(tier: LoyaltyTier): LoyaltyTier | null {
  const idx = tierRank(tier);
  return idx >= 0 && idx < TIER_ORDER.length - 1 ? TIER_ORDER[idx + 1]! : null;
}

export function pointsForTier(tier: LoyaltyTier): number {
  const t = TIER_THRESHOLDS.find((x) => x.tier === tier);
  return t?.minQualifyingPoints ?? 0;
}

export function qualificationWindow(at: string, qualifyingPoints: number, tier: LoyaltyTier): TierWindow {
  const start = new Date(at);
  const end = new Date(start);
  end.setUTCFullYear(end.getUTCFullYear() + 1);
  return {
    startsAt: start.toISOString(),
    endsAt: end.toISOString(),
    qualifyingPoints,
  };
}

export function hasQualifiedForT(points: number): boolean {
  return tierFromPoints(points) !== "bronze";
}

export function tierDisplay(tier: LoyaltyTier): string {
  return tier.charAt(0).toUpperCase() + tier.slice(1);
}
