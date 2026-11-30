import { extensionFor } from "./http/extensions";
import { seedDemoShop } from "./seed/demo-shop";
import { createDeps, createServer, type AppDeps } from "./server";
import { createWebHandler } from "./web/serve";

/** One fetch handler for the storefront (HTML, assets) and the JSON API. */
export async function createFetchHandler(deps: AppDeps = createDeps()): Promise<(req: Request) => Promise<Response>> {
  const web = await createWebHandler();
  const api = createServer(deps);
  return async (req) => (await web(req)) ?? api(req);
}

if (import.meta.main) {
  const deps = createDeps();
  const adminEmail = process.env.ADMIN_EMAIL ?? "admin@shopkeep.local";
  const adminPassword = process.env.ADMIN_PASSWORD ?? "admin-password";
  const summary = await seedDemoShop(deps, { adminEmail, adminPassword });
  const port = Number(process.env.PORT ?? 3000);
  Bun.serve({ port, fetch: await createFetchHandler(deps) });

  // Deliver queued e-mails/SMS (in-memory transports) in the background.
  const { notifications, platform } = extensionFor(deps).services;
  setInterval(() => notifications.outbox.process(platform.clock.now()), 5_000).unref();

  console.log(`shopkeep listening on :${port} — ${summary.products} products, ${summary.customers} customers, ${summary.orders} orders`);
  console.log(`admin login: ${adminEmail} / ${adminPassword}`);
}
