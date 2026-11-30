import { Cart } from "../../src/cart";
import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import { createPlatform } from "../../src/platform/platform";
import { createReportingModule, type OrderMeta, type RefundRecord } from "../../src/reporting";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";
import { isoDay } from "../../src/util/dates";

export const staff: Principal = { userId: "u1", email: "staff@shop.test", role: "staff", sessionId: "s" };
export const customer: Principal = { userId: "u2", email: "c@shop.test", role: "customer", customerId: "cus_1", sessionId: "s2" };

/** Core orders are timestamped with the real clock, so reports are taken for "today". */
export const today = () => isoDay(new Date());

export async function setup() {
  const deps = createDeps();
  deps.catalog.add({ sku: "TEA-1", name: "Sencha", category: "tea", price: 1000, tags: [] });
  deps.catalog.add({ sku: "KET-1", name: "Kettle", category: "kitchen", price: 3000, tags: [] });
  await deps.inventory.setStock("TEA-1", 100);
  await deps.inventory.setStock("KET-1", 100);
  const meta = new Map<string, OrderMeta>();
  const refunds: RefundRecord[] = [];
  const p = createPlatform(deps, { clock: new ManualClock(new Date()) });
  const reporting = createReportingModule(p, { orderMeta: (id) => meta.get(id), refunds: () => refunds });
  const router = new Router();
  reporting.register(router);

  const order = async (items: [string, number][]) => {
    const cart = new Cart(deps.catalog);
    for (const [sku, qty] of items) cart.addItem(sku, qty);
    return deps.orders.checkout(cart);
  };
  const call = async (path: string, principal: Principal | null = staff) => {
    const url = new URL(`http://shop.test${path}`);
    return (await router.handle({ req: new Request(url), url, query: url.searchParams, deps, requestId: "t", principal: principal ?? undefined }))!;
  };
  return { deps, meta, refunds, reporting, order, call };
}
