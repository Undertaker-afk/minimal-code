import { beforeEach, expect, test } from "bun:test";
import { parseProducts } from "../../src/csv";
import { extensionFor } from "../../src/http/extensions";
import { SEED_CSV } from "../../src/seed";
import { createDeps, createServer, type AppDeps } from "../../src/server";

let deps: AppDeps;
let handle: (req: Request) => Promise<Response>;
async function call(method: string, path: string, body?: unknown, token?: string) {
  const headers: Record<string, string> = token ? { authorization: `Bearer ${token}` } : {};
  const r = await handle(new Request(`http://test${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) }));
  const text = await r.text();
  return { status: r.status, body: text ? JSON.parse(text) : undefined, headers: r.headers };
}

beforeEach(() => {
  deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) {
    deps.catalog.add(p);
    deps.inventory.setStock(p.sku, 10);
  }
  handle = createServer(deps);
});

test("unknown paths fall through to the core 404; /api paths get extension errors", async () => {
  expect((await call("GET", "/nope")).status).toBe(404);
  expect((await call("GET", "/api/nope")).status).toBe(404);
  const unauth = await call("GET", "/api/admin/orders");
  expect(unauth.status).toBe(401);
  expect(unauth.body.code).toBe("unauthorized");
  expect(unauth.headers.get("cache-control")).toBe("no-store");
});

test("extension state is isolated per AppDeps", () => {
  expect(extensionFor(deps)).toBe(extensionFor(deps));
  expect(extensionFor(createDeps())).not.toBe(extensionFor(deps));
});

test("checkout journey: register, quote, order, fulfilment, payment, details, admin", async () => {
  const reg = await call("POST", "/api/auth/register", { email: "mia@example.com", password: "long-enough", name: "Mia" });
  expect(reg.status).toBe(201);
  const token = reg.body.token;

  const quote = await call("POST", "/api/checkout/quote", { lines: [{ sku: "KET-001", qty: 1 }], country: "DE", shippingRateId: "dhl-standard" });
  expect(quote.status).toBe(200);
  expect(quote.body.goodsTotal).toBe(5400);
  expect(quote.body.tax.gross).toBe(5400);
  expect(quote.body.grandTotal).toBe(5400 + quote.body.shippingPrice);

  const { body: { id: cartId } } = await call("POST", "/carts");
  await call("POST", `/carts/${cartId}/items`, { sku: "KET-001", qty: 1 });
  const order = (await call("POST", `/carts/${cartId}/checkout`)).body;

  const address = { line1: "Kastanienallee 1", city: "Berlin", postalCode: "10435", country: "DE" };
  const ful = await call("POST", `/api/orders/${order.id}/fulfilment`, { email: "mia@example.com", name: "Mia", address, shippingRateId: "dhl-standard" }, token);
  expect(ful.status).toBe(201);
  expect(ful.body.grandTotal).toBe(quote.body.grandTotal);

  const intent = await call("POST", "/api/payments/intents", { orderId: order.id, method: "card" });
  expect(intent.body.amount).toBe(quote.body.grandTotal);
  const paid = await call("POST", `/api/payments/intents/${intent.body.id}/confirm`, { card: { number: "4242424242424242", expMonth: 12, expYear: 2030, cvc: "123", name: "Mia" } });
  expect(paid.body.status).toBe("succeeded");
  await extensionFor(deps).services.platform.bus.drain();

  const details = await call("GET", `/api/orders/${order.id}/details`);
  expect(details.body.status).toBe("paid");
  expect(details.body.payment.status).toBe("succeeded");

  const history = await call("GET", "/api/account/orders", undefined, token);
  expect(history.body.map((o: { id: string }) => o.id)).toEqual([order.id]);

  await extensionFor(deps).services.auth.users.ensureAdmin("admin@shop.test", "admin-password");
  const admin = (await call("POST", "/api/auth/login", { email: "admin@shop.test", password: "admin-password" })).body.token;
  const list = await call("GET", "/api/admin/orders", undefined, admin);
  expect(list.body.total).toBe(1);
  const today = new Date().toISOString().slice(0, 10);
  const report = await call("GET", `/api/admin/reports/sales?from=${today}&to=${today}&groupBy=day`, undefined, admin);
  expect(report.body.totals.orders).toBe(1);
  const summary = await call("GET", `/api/admin/analytics/summary?from=${today}&to=${today}`, undefined, admin);
  expect(summary.body.revenue).toBe(quote.body.grandTotal);
});

test("a declined card leaves the order payable", async () => {
  const { body: { id: cartId } } = await call("POST", "/carts");
  await call("POST", `/carts/${cartId}/items`, { sku: "TEA-001", qty: 2 });
  const order = (await call("POST", `/carts/${cartId}/checkout`)).body;
  const address = { line1: "Rue 1", city: "Paris", postalCode: "75009", country: "FR" };
  await call("POST", `/api/orders/${order.id}/fulfilment`, { email: "guest@example.com", name: "Guest", address, shippingRateId: "dpd-classic" });
  const card = { number: "4000000000000002", expMonth: 1, expYear: 2031, cvc: "999", name: "Guest" };
  const first = await call("POST", "/api/payments/intents", { orderId: order.id, method: "card" });
  expect((await call("POST", `/api/payments/intents/${first.body.id}/confirm`, { card })).body.status).toBe("failed");
  const retry = await call("POST", "/api/payments/intents", { orderId: order.id, method: "invoice" });
  expect(retry.status).toBe(201);
  expect((await call("POST", `/api/payments/intents/${retry.body.id}/confirm`, {})).body.status).toBe("succeeded");
});

test("search and product info cover the core catalog", async () => {
  const res = await call("GET", "/api/search?q=chocolat");
  expect(res.body.items.map((p: { sku: string }) => p.sku).sort()).toEqual(["CHO-001", "CHO-002"]);
  const info = await call("GET", "/api/products/TEA-001/info");
  expect(info.body.stock).toBe(10);
  expect(info.body.description).toContain("sencha");
});
