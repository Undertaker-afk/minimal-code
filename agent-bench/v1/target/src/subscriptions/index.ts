import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { BoundedContext } from "../http/contexts";
import { PlanStore } from "./plan";
import { SubscriptionService } from "./service";
import { registerSubscriptionRoutes } from "./routes";

export type { Plan, Subscription, SubscriptionInvoice } from "./types";
export { SubscriptionService } from "./service";

export function createSubscriptionContext(platform: Platform): BoundedContext {
  const plans = new PlanStore(platform);
  const service = new SubscriptionService(plans, platform);
  return {
    name: "subscriptions",
    register(router: Router) {
      registerSubscriptionRoutes(router, service);
    },
  };
}
