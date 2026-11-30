import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { BoundedContext } from "../http/contexts";
import { GiftCardService } from "./service";
import { registerGiftCardRoutes } from "./routes"
export function createGiftCardContext(platform: Platform): BoundedContext {
  const service = new GiftCardService(platform);
  return {
    name: "giftcards",
    register(router: Router) {
      registerGiftCardRoutes(router, service);
    },
  };
}
