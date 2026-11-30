import { beforeEach, expect, test } from "bun:test";
import { parseProducts } from "../src/csv";
import { SEED_CSV } from "../src/seed";
import { createDeps, createServer } from "../src/server";

let handle: (req: Request) => Promise<Response>;
const call = (method: string, path: string, body?: unknown) =>
  handle(new Request(`http://test${path}`, { method, body: body === undefined ? undefined : JSON.stringify(body) }));

beforeEach(() => {
  const deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) {
    deps.catalog.add(p);
    deps.inventory.setStock(p.sku, 5);
  }
  handle = createServer(deps);
});

test("health", async () => {
  expect(await (await call("GET", "/health")).json()).toEqual({ ok: true });
});

test("lists products", async () => {
  const r = await call("GET", "/products");
  expect(r.status).toBe(200);
  expect((await r.json()).length).toBe(8);
});

test("cart to order", async () => {
  const { id } = await (await call("POST", "/carts")).json();
  await call("POST", `/carts/${id}/items`, { sku: "TEA-002", qty: 2 });
  const r = await call("POST", `/carts/${id}/checkout`);
  expect(r.status).toBe(201);
  const order = await r.json();
  expect(order.totals.total).toBe(780);
  expect((await call("GET", `/orders/${order.id}`)).status).toBe(200);
});
