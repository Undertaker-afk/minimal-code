import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { BoundedContext } from "../http/contexts";
import { LoyaltyService } from "./service";
import type { LoyaltyAccount } from "./types";
import { registerLoyaltyRoutes } from "./routes";

export type { Campaign, CampaignAward, EarnRequest, EarnResult, BurnResult } from "./types";
export type { LoyaltyAccount, LoyaltyTier, TierWindow } from "./types";
export type { PointsEntry } from "./types";

export function createLoyaltyContext(platform: Platform): BoundedContext {
  const service = new LoyaltyService(platform);
  return {
    name: "loyalty",
    register(router: Router) {
      registerLoyaltyRoutes(router, service);
    },

  };
}
