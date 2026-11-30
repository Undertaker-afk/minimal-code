import { beforeEach, expect, test } from "bun:test";
import { parseProducts } from "../../src/csv";
import { applyDiscounts, parseDiscount, type CartLine } from "../../src/discounts";
import { SEED_CSV } from "../../src/seed";
import { createDeps, createServer } from "../../src/server";

const lines: CartLine[] = [
  { sku: "TEA-002", category: "tea", unitPrice: 390, qty: 7 },
  { sku: "MUG-001", category: "kitchen", unitPrice: 1200, qty: 1 },
];

test("buy 2 get 1 free", () => {
  const r = applyDiscounts(lines, [{ kind: "bxgy", code: "B2G1", sku: "TEA-002", buy: 2, get: 1 } as any]);
  expect(r).toEqual({ subtotal: 7 * 390 + 1200, discount: 2 * 390, total: 5 * 390 + 1200 });
});

test("not enough units, or sku not in cart", () => {
  const few: CartLine[] = [{ sku: "TEA-002", category: "tea", unitPrice: 390, qty: 2 }];
  expect(applyDiscounts(few, [{ kind: "bxgy", code: "B2G1", sku: "TEA-002", buy: 2, get: 1 } as any]).discount).toBe(0);
  expect(applyDiscounts(lines, [{ kind: "bxgy", code: "X", sku: "NOPE", buy: 1, get: 1 } as any]).discount).toBe(0);
});

test("combines with percentage on the subtotal", () => {
  const r = applyDiscounts(lines, [
    { kind: "bxgy", code: "B1G1", sku: "MUG-001", buy: 1, get: 1 } as any,
    { kind: "percentage", code: "P10", percent: 10 },
  ]);
  // MUG qty 1 -> no free unit; 10% of 3930 = 393
  expect(r).toEqual({ subtotal: 3930, discount: 393, total: 3537 });
});

test("parseDiscount validates all kinds", () => {
  expect(parseDiscount({ kind: "percentage", code: "P", percent: 10 })).toEqual({ kind: "percentage", code: "P", percent: 10 });
  expect(parseDiscount({ kind: "fixed", code: "F", amount: 500, minSubtotal: 1000 })).toEqual({ kind: "fixed", code: "F", amount: 500, minSubtotal: 1000 });
  expect(parseDiscount({ kind: "bxgy", code: "B", sku: "TEA-002", buy: 2, get: 1 })).toEqual({ kind: "bxgy", code: "B", sku: "TEA-002", buy: 2, get: 1 } as any);
  for (const bad of [
    null,
    "x",
    {},
    { kind: "nope", code: "X" },
    { kind: "percentage", code: "", percent: 10 },
    { kind: "percentage", code: "P", percent: 0 },
    { kind: "percentage", code: "P", percent: 101 },
    { kind: "fixed", code: "F", amount: 1.5 },
    { kind: "fixed", code: "F", amount: -1 },
    { kind: "bxgy", code: "B", sku: "", buy: 1, get: 1 },
    { kind: "bxgy", code: "B", sku: "S", buy: 0, get: 1 },
    { kind: "bxgy", code: "B", sku: "S", buy: 1, get: 1.5 },
  ]) {
    expect(() => parseDiscount(bad)).toThrow();
  }
});

let handle: (req: Request) => Promise<Response>;
const call = (method: string, path: string, body?: unknown) =>
  handle(new Request(`http://test${path}`, { method, body: body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body) }));
beforeEach(() => {
  const deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) { deps.catalog.add(p); deps.inventory.setStock(p.sku, 50); }
  handle = createServer(deps);
});

test("POST /carts/:id/discounts", async () => {
  const { id } = await (await call("POST", "/carts")).json();
  await call("POST", `/carts/${id}/items`, { sku: "TEA-002", qty: 3 });
  const r = await call("POST", `/carts/${id}/discounts`, { kind: "bxgy", code: "B2G1", sku: "TEA-002", buy: 2, get: 1 });
  expect(r.status).toBe(200);
  const body = await r.json();
  expect(body.totals).toEqual({ subtotal: 1170, discount: 390, total: 780 });
  const bad = await call("POST", `/carts/${id}/discounts`, { kind: "bxgy", code: "X", sku: "TEA-002", buy: 0, get: 1 });
  expect(bad.status).toBe(400);
  const dup = await call("POST", `/carts/${id}/discounts`, { kind: "bxgy", code: "B2G1", sku: "TEA-002", buy: 2, get: 1 });
  expect(dup.status).toBe(409);
  const order = await (await call("POST", `/carts/${id}/checkout`)).json();
  expect(order.totals.total).toBe(780);
});
