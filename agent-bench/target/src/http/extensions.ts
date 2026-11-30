import type { AppDeps } from "../server";
import { createServices, type Services } from "./services";
import { buildApiRouter } from "./api";
import type { Router } from "./router";

/**
 * Entry point for the `/api/...` routes. The core server delegates here for every request
 * it does not handle itself. Extension state is created lazily per `AppDeps` instance, so
 * `createDeps()` stays unchanged and every test server gets isolated state.
 */
interface Extension {
  services: Services;
  router: Router;
}

const extensions = new WeakMap<AppDeps, Extension>();
let requestCounter = 0;

export function extensionFor(deps: AppDeps): Extension {
  let ext = extensions.get(deps);
  if (!ext) {
    const services = createServices(deps);
    ext = { services, router: buildApiRouter(services) };
    extensions.set(deps, ext);
  }
  return ext;
}

/** Returns a response for `/api/...` paths, or undefined so the caller can answer 404. */
export async function handleExtensions(req: Request, url: URL, deps: AppDeps): Promise<Response | undefined> {
  if (!url.pathname.startsWith("/api/")) return undefined;
  const requestId = req.headers.get("x-request-id") ?? `req_${(++requestCounter).toString(36)}`;
  return extensionFor(deps).router.handle({ req, url, query: url.searchParams, deps, requestId });
}
