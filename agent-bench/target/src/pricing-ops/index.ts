import type { ContextFactory } from "../http/contexts";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { registerPricingOpsRoutes } from "./routes";
import { PricingOpsService } from "./pricing-ops-service";

export interface PricingOpsModule {
  register(router: Router): void;
}

export function createPricingOpsModule(p: Platform): PricingOpsModule {
  const pricing = new PricingOpsService();
  return {
    register(router) {
      registerPricingOpsRoutes(router, pricing, p);
    },
  };
}

export const contexts: ContextFactory[] = [
  (platform, core) => ({
    name: "pricing-ops",
    register(router) {
      createPricingOpsModule(platform).register(router);
    },
  }),
];