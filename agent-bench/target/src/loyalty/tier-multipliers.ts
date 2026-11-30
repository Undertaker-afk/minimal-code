import type { LoyaltyTier } from "./types";

export function earnMultiplierForTier(tier: LoyaltyTier): number {
  switch (tier) {
    case "bronze":
      return 1;
    case "silver":
      return 1.1;
    case "gold":
      return 1.25;
    case "platinum":
      return 1.5;
  }
}

export function tierDiscountCap(tier: LoyaltyTier): number {
  switch (tier) {
    case "bronze":
      return 5_000;
    case "silver":
      return 10_000;
    case "gold":
      return 20_000;
    case "platinum":
      return 30_000;
  }
}
