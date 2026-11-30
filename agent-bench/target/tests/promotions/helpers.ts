import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import { createPlatform, type Platform } from "../../src/platform/platform";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";

export function setup(start = "2026-01-05T09:00:00Z"): { p: Platform; clock: ManualClock } {
  const clock = new ManualClock(start); // a Monday
  const deps = createDeps();
  deps.catalog.add({ sku: "TEA-1", name: "Green Tea", category: "tea", price: 450, tags: [] });
  deps.catalog.add({ sku: "MUG-1", name: "Mug", category: "kitchen", price: 1200, tags: [] });
  deps.catalog.add({ sku: "KET-1", name: "Kettle", category: "kitchen", price: 5400, tags: [] });
  return { p: createPlatform(deps, { clock }), clock };
}

export const staff: Principal = { userId: "u1", email: "staff@shop.test", role: "staff", sessionId: "s1" };
export const customer: Principal = { userId: "u2", email: "ann@example.com", role: "customer", customerId: "cus_1", sessionId: "s2" };

export async function call(router: Router, p: Platform, method: string, path: string, body?: unknown, principal?: Principal) {
  const url = new URL(`http://shop.test${path}`);
  const req = new Request(url, { method, body: body === undefined ? undefined : JSON.stringify(body) });
  const res = await router.handle({ req, url, query: url.searchParams, deps: p.deps, requestId: "t", principal });
  if (!res) throw new Error(`no route for ${method} ${path}`);
  return { status: res.status, body: res.status === 204 ? undefined : await res.json() };
}
