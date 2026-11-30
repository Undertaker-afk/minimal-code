import { CONTEXT_FACTORIES } from "./contexts";
import { noStore, requestIdHeader } from "./middleware";
import { Router } from "./router";
import type { Services } from "./services";

/** Assembles the /api router: shared middleware, authentication, then every domain's routes. */
export function buildApiRouter(s: Services): Router {
  const router = new Router().use(requestIdHeader).use(noStore).use(s.auth.middleware);
  for (const module of [
    s.auth,
    s.customers,
    s.tax,
    s.shipping,
    s.checkout,
    s.fulfilment,
    s.payments,
    s.promotions,
    s.notifications,
    s.analytics,
    s.reporting,
    s.search,
    s.importExport,
    s.admin,
  ]) {
    module.register(router);
  }
  for (const factory of CONTEXT_FACTORIES) factory(s.platform, s).register(router);
  return router;
}
