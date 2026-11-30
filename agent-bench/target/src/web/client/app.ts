import type { ApiClient } from "./core/api";
import type { Navigator } from "./core/navigation";
import type { Params } from "./core/router";
import { paths } from "./paths";
import type { Tracker } from "./services/analytics";
import type { CartSync } from "./services/cart-sync";
import type { Flags } from "./services/flags";
import type { Session } from "./services/session";

export interface App {
  api: ApiClient;
  session: Session;
  cart: CartSync;
  tracker: Tracker;
  flags: Flags;
  nav: Navigator;
}

export interface PageContext {
  app: App;
  params: Params;
  query: URLSearchParams;
  url: URL;
  signal: AbortSignal;
}

export type Page = (ctx: PageContext) => Node | Promise<Node>;

/** Wraps a page so anonymous visitors are sent to the login page and come back afterwards. */
export function requireUser(page: Page): Page {
  return (ctx) => {
    if (ctx.app.session.user) return page(ctx);
    ctx.app.nav.navigate(paths.login(ctx.url.pathname + ctx.url.search), { replace: true });
    return document.createDocumentFragment();
  };
}

export function requireStaff(page: Page): Page {
  return requireUser((ctx) => {
    if (ctx.app.session.isStaff()) return page(ctx);
    ctx.app.nav.navigate(paths.login(ctx.url.pathname), { replace: true });
    return document.createDocumentFragment();
  });
}
