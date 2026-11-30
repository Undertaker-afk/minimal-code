import type { App } from "./app";
import { createApi } from "./core/api";
import { createNavigator } from "./core/navigation";
import { matchRoute } from "./core/router";
import { safeStorage } from "./core/storage";
import { renderHeader } from "./components/header";
import { errorState } from "./components/states";
import { notFoundPage } from "./pages/not-found";
import { ROUTE_TABLE } from "./routes";
import { beaconSender, Tracker } from "./services/analytics";
import { CartSync } from "./services/cart-sync";
import { Flags } from "./services/flags";
import { Session } from "./services/session";

async function boot(): Promise<void> {
  const local = safeStorage("local");
  const session = new Session(local);
  const api = createApi({ token: () => session.token() });
  session.attach(api);
  const flags = new Flags();
  await Promise.all([flags.load(api), session.refresh()]);

  const tracker = new Tracker({ storage: safeStorage("session"), send: beaconSender() });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") void tracker.flush();
  });

  const outlet = document.getElementById("main")!;
  // The navigator's callbacks close over `app` and `header`; they first run in nav.start().
  const nav = createNavigator({
    outlet,
    siteName: flags.settings.shopName,
    async resolve(url, signal) {
      const match = matchRoute(ROUTE_TABLE, url.pathname);
      if (!match) return notFoundPage();
      try {
        return await match.route.page({ app, params: match.params, query: url.searchParams, url, signal });
      } catch (err) {
        return errorState(err, () => nav.reload());
      }
    },
    afterRender(url) {
      header.setActive(url.pathname);
      tracker.track("page_view", { path: url.pathname });
    },
  });
  const app: App = { api, session, flags, tracker, nav, cart: new CartSync(api, local) };
  const header = renderHeader(document.getElementById("site-header")!, app);
  nav.start();
}

void boot();
