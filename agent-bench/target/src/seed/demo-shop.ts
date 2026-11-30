import { parseProducts } from "../csv";
import { extensionFor } from "../http/extensions";
import { SEED_CSV } from "../seed";
import { createServer, type AppDeps } from "../server";
import { addDays } from "../util/dates";
import { CORE_DESCRIPTIONS, DEMO_PRODUCTS } from "./demo-catalog";
import { DEMO_CUSTOMERS, DEMO_PROMOTIONS } from "./demo-people";
import { seededRandom } from "./random";

export interface DemoShopOptions {
  adminEmail: string;
  adminPassword: string;
  /** Number of storefront sessions to simulate for analytics. */
  sessions?: number;
  random?: () => number;
}

export interface DemoShopSummary {
  products: number;
  customers: number;
  orders: number;
  analyticsEvents: number;
}

type Handler = (req: Request) => Promise<Response>;

/** Calls the shop's own HTTP API, so the demo data goes through the same validation as real traffic. */
function apiClient(handle: Handler) {
  return async <T = any>(method: string, path: string, body?: unknown, token?: string): Promise<T> => {
    const headers: Record<string, string> = { "content-type": "application/json" };
    if (token) headers.authorization = `Bearer ${token}`;
    const res = await handle(new Request(`http://seed.local${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) }));
    const text = await res.text();
    if (!res.ok) throw new Error(`seed: ${method} ${path} -> ${res.status} ${text}`);
    return (text ? JSON.parse(text) : undefined) as T;
  };
}

/**
 * Fills a fresh shop with a demo catalog, staff accounts, promotions, customers with
 * addresses, a handful of orders in different fulfilment states and browsing analytics.
 */
export async function seedDemoShop(deps: AppDeps, opts: DemoShopOptions): Promise<DemoShopSummary> {
  const random = opts.random ?? seededRandom(42);
  const pick = <T>(items: readonly T[]): T => items[Math.floor(random() * items.length)];
  const { services } = extensionFor(deps);
  const api = apiClient(createServer(deps));

  for (const p of parseProducts(SEED_CSV)) {
    deps.catalog.add(p);
    await deps.inventory.setStock(p.sku, CORE_DESCRIPTIONS[p.sku]?.stock ?? 20);
  }
  for (const { stock, description: _description, ...product } of DEMO_PRODUCTS) {
    deps.catalog.add(product);
    await deps.inventory.setStock(product.sku, stock);
  }
  const products = deps.catalog.all();

  await services.auth.users.ensureAdmin(opts.adminEmail, opts.adminPassword);
  const admin = await api<{ token: string }>("POST", "/api/auth/login", { email: opts.adminEmail, password: opts.adminPassword });

  for (const promo of DEMO_PROMOTIONS) {
    const created = services.promotions.service.createPromotion(promo.definition);
    for (const code of promo.codes) services.promotions.coupons.create(created.id, code);
  }

  const shoppers: { token: string; email: string; name: string; address: (typeof DEMO_CUSTOMERS)[number]["address"] }[] = [];
  for (const c of DEMO_CUSTOMERS) {
    const { token } = await api<{ token: string }>("POST", "/api/auth/register", { email: c.email, password: c.password, name: c.name });
    await api("POST", "/api/account/addresses", { ...c.address, name: c.name, isDefault: true }, token);
    if (c.phone) await api("PATCH", "/api/account", { phone: c.phone, marketingOptIn: true }, token);
    shoppers.push({ token, email: c.email, name: c.name, address: c.address });
  }

  // Orders: each shopper buys once or twice; later ones move further through fulfilment.
  let orders = 0;
  for (const [i, shopper] of [...shoppers, ...shoppers.slice(0, 4)].entries()) {
    const { id: cartId } = await api<{ id: string }>("POST", "/carts");
    const lineCount = 1 + Math.floor(random() * 3);
    for (let n = 0; n < lineCount; n++) {
      const product = pick(products.filter((p) => deps.inventory.available(p.sku) > 3));
      await api("POST", `/carts/${cartId}/items`, { sku: product.sku, qty: 1 + Math.floor(random() * 2) });
    }
    const order = await api<{ id: string }>("POST", `/carts/${cartId}/checkout`);
    const { address } = shopper;
    await api("POST", `/api/orders/${order.id}/fulfilment`, {
      email: shopper.email,
      name: shopper.name,
      address: { line1: address.line1, city: address.city, postalCode: address.postalCode, country: address.country },
      shippingRateId: address.country === "DE" ? "dhl-standard" : "dpd-classic",
    }, shopper.token);
    orders++;
    if (i % 5 === 4) continue; // left unpaid
    const intent = await api<{ id: string }>("POST", "/api/payments/intents", { orderId: order.id, method: i % 3 === 0 ? "invoice" : "card" });
    const card = { number: "4242424242424242", expMonth: 12, expYear: 2030, cvc: "123", name: shopper.name };
    await api("POST", `/api/payments/intents/${intent.id}/confirm`, i % 3 === 0 ? {} : { card });
    if (i % 2 === 0) {
      const shipment = await api<{ id: string }>("POST", `/api/admin/orders/${order.id}/shipments`, {}, admin.token);
      await api("POST", `/api/admin/shipments/${shipment.id}/events`, { status: "picked_up", location: "Leipzig Hub" }, admin.token);
      if (i % 4 === 0) await api("POST", `/api/admin/shipments/${shipment.id}/events`, { status: "delivered", location: address.city }, admin.token);
    }
  }

  // Browsing sessions spread over the last two weeks, for the analytics dashboard.
  const now = services.platform.clock.now();
  const sessionCount = opts.sessions ?? 120;
  let analyticsEvents = 0;
  for (let s = 0; s < sessionCount; s++) {
    const sessionId = `demo-${s}`;
    let at = addDays(now, -Math.floor(random() * 14)).getTime() - Math.floor(random() * 8 * 3_600_000);
    const step = () => new Date((at += 20_000 + Math.floor(random() * 90_000))).toISOString();
    const events: Record<string, unknown>[] = [{ type: "page_view", sessionId, path: "/shop", at: step() }];
    const viewed = Array.from({ length: 1 + Math.floor(random() * 4) }, () => pick(products));
    for (const p of viewed) events.push({ type: "product_view", sessionId, sku: p.sku, path: `/shop/p/${p.sku}`, at: step() });
    if (random() < 0.3) events.push({ type: "search", sessionId, query: pick(["matcha", "kettle", "decaf", "mug", "honey"]), at: step() });
    if (random() < 0.45) {
      events.push({ type: "add_to_cart", sessionId, sku: viewed[0].sku, at: step() });
      if (random() < 0.5) events.push({ type: "checkout_start", sessionId, at: step() });
    }
    const res = await api<{ accepted: number }>("POST", "/api/analytics/events", { events });
    analyticsEvents += res.accepted;
  }

  await services.platform.bus.drain();
  services.notifications.outbox.process(services.platform.clock.now());
  return { products: products.length, customers: shoppers.length, orders, analyticsEvents };
}
