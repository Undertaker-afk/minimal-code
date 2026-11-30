import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { CouponBook } from "./coupons";
import type { PromotionEngine } from "./engine";
import type { ResolvedCode } from "./resolve";
import { registerPromotionRoutes } from "./routes";
import { registerPromotionAdminRoutes } from "./routes-admin";
import { createPromotionsService, type FreeShippingInput, type PromotionsService } from "./service";
import type { CustomerContextPort } from "./types";

export type { Promotion, Condition, Action, Schedule } from "./types";
export type { ResolvedCode } from "./resolve";
export type { FreeShippingInput, PromotionInput } from "./service";

export interface PromotionsPorts {
  /** Segment and number of previous orders, for customer_segment / first_order conditions. */
  customerContext?: CustomerContextPort;
}

export interface PromotionsModule {
  engine: PromotionEngine;
  coupons: CouponBook;
  service: PromotionsService;
  isFreeShipping(input: FreeShippingInput): boolean;
  resolveCode(code: string, customerKey?: string): ResolvedCode;
  register(router: Router): void;
}

export function createPromotionsModule(p: Platform, ports: PromotionsPorts = {}): PromotionsModule {
  const service = createPromotionsService(p, ports.customerContext);
  return {
    engine: service.engine,
    coupons: service.coupons,
    service,
    isFreeShipping: service.isFreeShipping,
    resolveCode: service.resolveCode,
    register(router) {
      registerPromotionRoutes(router, service);
      registerPromotionAdminRoutes(router, service);
    },
  };
}
