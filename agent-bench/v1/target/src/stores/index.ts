import type { ContextFactory } from "../http/contexts";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { registerStoreRoutes } from "./routes";
import { StoreService } from "./store-service";

export interface StoreModule {
  register(router: Router): void;
}

export function createStoreModule(p: Platform): StoreModule {
  const store = new StoreService();
  return {
    register(router) {
      registerStoreRoutes(router, store, p);
    },
  };
}

export const contexts: ContextFactory[] = [
  (platform, core) => ({
    name: "stores",
    register(router) {
      createStoreModule(platform).register(router);
    },
  }),
];