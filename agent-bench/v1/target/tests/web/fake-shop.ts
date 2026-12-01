import type { Discount, ServerCart } from "../../src/web/client/types";

const PRICES: Record<string, { price: number; category: string }> = {
  "TEA-001": { price: 450, category: "tea" },
  "MUG-001": { price: 1200, category: "kitchen" },
};

const CODES: Record<string, { code: string; title: string; discount?: Discount; freeShipping?: boolean }> = {
  SAVE10: { code: "SAVE10", title: "10% off", discount: { kind: "percentage", code: "SAVE10", percent: 10 } },
  SHIPFREE: { code: "SHIPFREE", title: "Free shipping", freeShipping: true },
};

/**
 * In-memory stand-in for the core cart API plus the promo lookup, as a `fetch` implementation.
 * `discounts: false` models the core server without the discounts endpoint.
 */
export function fakeShop(opts: { discounts?: boolean } = {}) {
  const carts = new Map<string, { lines: Map<string, number>; discounts: Discount[] }>();
  const calls: string[] = [];
  let next = 1;

  const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
  const view = (id: string): ServerCart => {
    const c = carts.get(id)!;
    const items = [...c.lines].map(([sku, qty]) => ({ sku, qty, unitPrice: PRICES[sku].price, category: PRICES[sku].category }));
    const subtotal = items.reduce((a, l) => a + l.unitPrice * l.qty, 0);
    const discount = c.discounts.reduce((a, d) => a + (d.kind === "percentage" ? Math.round((subtotal * d.percent) / 100) : d.amount), 0);
    return { id, items, totals: { subtotal, discount, total: subtotal - discount } };
  };

  const fetch = async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const url = new URL(String(input), "http://shop.test");
    const method = init?.method ?? "GET";
    calls.push(`${method} ${url.pathname}`);
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    const parts = url.pathname.split("/").filter(Boolean);

    if (parts[0] === "api" && parts[1] === "promotions") {
      const hit = CODES[decodeURIComponent(parts[3])];
      return hit ? json(hit) : json({ error: "Unknown or expired code", code: "not_found" }, 404);
    }
    if (parts[0] !== "carts") return json({ error: "not found" }, 404);
    if (method === "POST" && parts.length === 1) {
      const id = `c${next++}`;
      carts.set(id, { lines: new Map(), discounts: [] });
      return json({ id }, 201);
    }
    const cart = carts.get(parts[1]);
    if (!cart) return json({ error: "cart not found" }, 404);
    if (method === "GET" && parts.length === 2) return json(view(parts[1]));
    if (method === "POST" && parts[2] === "items") {
      if (!PRICES[body.sku]) return json({ error: `unknown product: ${body.sku}` }, 500);
      cart.lines.set(body.sku, (cart.lines.get(body.sku) ?? 0) + body.qty);
      return json(view(parts[1]));
    }
    if (method === "POST" && parts[2] === "discounts" && opts.discounts !== false) {
      if (cart.discounts.some((d) => d.code === body.code)) return json({ error: { code: "conflict", message: "discount already applied" } }, 409);
      cart.discounts.push(body);
      return json(view(parts[1]));
    }
    return json({ error: "not found" }, 404);
  };

  return { fetch: fetch as typeof globalThis.fetch, carts, calls, forget: (id: string) => carts.delete(id) };
}
