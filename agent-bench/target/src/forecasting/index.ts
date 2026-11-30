import type { ContextFactory } from "../http/contexts";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { registerForecastingRoutes } from "./routes";
import { ForecastingService } from "./forecasting-service";

export interface ForecastingModule {
  register(router: Router): void;
}

export function createForecastingModule(p: Platform): ForecastingModule {
  const forecast = new ForecastingService();
  return {
    register(router) {
      registerForecastingRoutes(router, forecast, p);
    },
  };
}

export const contexts: ContextFactory[] = [
  (platform, core) => ({
    name: "forecasting",
    register(router) {
      createForecastingModule(platform).register(router);
    },
  }),
];