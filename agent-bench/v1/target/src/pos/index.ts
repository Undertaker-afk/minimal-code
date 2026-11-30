import type { ContextFactory } from "../http/contexts";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { registerPosRoutes } from "./routes";
import { PosService } from "./pos-service";

export interface PosModule {
  register(router: Router): void;
}

export function createPosModule(p: Platform): PosModule {
  const pos = new PosService();
  return {
    register(router) {
      registerPosRoutes(router, pos, p);
    },
  };
}

export const contexts: ContextFactory[] = [
  (platform, core) => ({
    name: "pos",
    register(router) {
      createPosModule(platform).register(router);
    },
  }),
];