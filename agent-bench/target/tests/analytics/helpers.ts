import { createAnalyticsModule } from "../../src/analytics";
import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import { createPlatform } from "../../src/platform/platform";
import type { ShopEvents } from "../../src/platform/events";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";

export const staff: Principal = { userId: "u1", email: "staff@shop.test", role: "staff", sessionId: "s" };
export const customer: Principal = { userId: "u2", email: "c@shop.test", role: "customer", customerId: "cus_1", sessionId: "s2" };

export function setup(start = "2026-01-07T12:00:00Z") {
  const deps = createDeps();
  deps.catalog.add({ sku: "TEA-1", name: "Sencha", category: "tea", price: 900, tags: [] });
  const clock = new ManualClock(start);
  const p = createPlatform(deps, { clock });
  const analytics = createAnalyticsModule(p);
  const router = new Router();
  analytics.register(router);
  const call = async (method: string, path: string, opts: { body?: unknown; principal?: Principal } = {}) => {
    const url = new URL(`http://shop.test${path}`);
    const req = new Request(url, { method, body: opts.body === undefined ? undefined : JSON.stringify(opts.body) });
    const res = (await router.handle({ req, url, query: url.searchParams, deps, requestId: "t", principal: opts.principal }))!;
    return { status: res.status, body: (await res.json()) as any };
  };
  return { deps, clock, p, analytics, call };
}

export function placed(overrides: Partial<ShopEvents["order.placed"]> = {}): ShopEvents["order.placed"] {
  return {
    orderId: "o1",
    email: "a@x.test",
    name: "A",
    country: "DE",
    lines: [{ sku: "TEA-1", category: "tea", unitPrice: 900, qty: 2 }],
    goodsTotal: 1800,
    shipping: 490,
    grandTotal: 2290,
    couponCodes: [],
    at: "2026-01-07T12:00:00Z",
    ...overrides,
  };
}
