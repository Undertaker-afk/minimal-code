import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import { createPlatform, type Platform } from "../../src/platform/platform";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";

export const PRODUCTS = [
  { sku: "TEA-001", name: "Green Tea Sencha", category: "tea", price: 450, tags: ["green", "organic"] },
  { sku: "TEA-002", name: "Black Tea Assam", category: "tea", price: 390, tags: ["black"] },
  { sku: "TEA-003", name: "Chai Spice", category: "tea", price: 525, tags: ["spiced", "black"] },
  { sku: "MUG-001", name: "Stoneware Mug", category: "kitchen", price: 1200, tags: ["ceramic"] },
  { sku: "MUG-002", name: "Travel Mug", category: "kitchen", price: 1999, tags: ["steel", "travel"] },
  { sku: "KET-001", name: "Gooseneck Kettle", category: "kitchen", price: 5400, tags: ["steel"] },
  { sku: "CHO-001", name: "Dunkle Schokolade", category: "snacks", price: 280, tags: ["vegan"] },
  { sku: "CRM-001", name: "Crème Brûlée Biscuits", category: "snacks", price: 350, tags: [] },
];

export function platform(): Platform & { clock: ManualClock } {
  const deps = createDeps();
  for (const p of PRODUCTS) {
    deps.catalog.add({ ...p, tags: [...p.tags] });
    deps.inventory.setStock(p.sku, p.sku === "MUG-002" ? 0 : 10);
  }
  return createPlatform(deps, { clock: new ManualClock() }) as Platform & { clock: ManualClock };
}

export const staff: Principal = { userId: "usr_2", email: "staff@shop.test", role: "staff", sessionId: "s2" };
export const admin: Principal = { userId: "usr_1", email: "admin@shop.test", role: "admin", sessionId: "s1" };
export const customer: Principal = { userId: "usr_3", email: "c@shop.test", role: "customer", customerId: "cus_1", sessionId: "s3" };

/** Calls a router built from `register` the way the integrator's /api handler does. */
export function caller(p: Platform, register: (r: Router) => void) {
  const router = new Router();
  register(router);
  return async (method: string, path: string, opts: { body?: string | object; principal?: Principal } = {}) => {
    const url = new URL(`http://test${path}`);
    const body = typeof opts.body === "string" || opts.body === undefined ? opts.body : JSON.stringify(opts.body);
    const req = new Request(url, { method, body });
    const res = await router.handle({ req, url, query: url.searchParams, deps: p.deps, requestId: "t", principal: opts.principal });
    if (!res) throw new Error(`no route for ${method} ${path}`);
    return res;
  };
}
