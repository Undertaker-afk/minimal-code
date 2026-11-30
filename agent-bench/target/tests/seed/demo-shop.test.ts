import { expect, test } from "bun:test";
import { extensionFor } from "../../src/http/extensions";
import { DEMO_PRODUCTS } from "../../src/seed/demo-catalog";
import { seedDemoShop } from "../../src/seed/demo-shop";
import { seededRandom } from "../../src/seed/random";
import { createDeps } from "../../src/server";

test("demo catalog has unique skus and sane data", () => {
  const skus = DEMO_PRODUCTS.map((p) => p.sku);
  expect(new Set(skus).size).toBe(skus.length);
  for (const p of DEMO_PRODUCTS) {
    expect(Number.isInteger(p.price) && p.price > 0).toBe(true);
    expect(p.description.length).toBeGreaterThan(20);
  }
});

test("seeded random is deterministic", () => {
  const a = seededRandom(7), b = seededRandom(7);
  expect([a(), a(), a()]).toEqual([b(), b(), b()]);
});

test("seedDemoShop builds a usable shop through the public API", async () => {
  const deps = createDeps();
  const summary = await seedDemoShop(deps, { adminEmail: "admin@shop.test", adminPassword: "admin-password", sessions: 10 });
  expect(summary).toMatchObject({ products: 50, customers: 6, orders: 10 });
  expect(deps.orders.all()).toHaveLength(10);
  const { services } = extensionFor(deps);
  const statuses = new Set(services.fulfilment.records.all().map((r) => r.status));
  expect(statuses.has("pending_payment")).toBe(true);
  expect(statuses.size).toBeGreaterThan(2);
  expect(services.promotions.resolveCode("WELCOME10")).toMatchObject({ discount: { kind: "percentage", percent: 10 } });
  expect(services.analytics.events.query({}).length).toBeGreaterThan(10);
});
