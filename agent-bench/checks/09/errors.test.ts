import { beforeEach, expect, test } from "bun:test";
import { Cart } from "../../src/cart";
import { Catalog } from "../../src/catalog";
import { parseProducts } from "../../src/csv";
import { AppError, ConflictError, NotFoundError, OutOfStockError, ValidationError } from "../../src/errors";
import { Inventory } from "../../src/inventory";
import { OrderService } from "../../src/orders";
import { SEED_CSV } from "../../src/seed";
import { createDeps, createServer } from "../../src/server";

function caught(fn: () => unknown): any {
  try { fn(); } catch (e) { return e; }
  throw new Error("expected throw");
}

test("error classes", () => {
  const e = new NotFoundError("x missing");
  expect(e).toBeInstanceOf(AppError);
  expect(e).toBeInstanceOf(Error);
  expect(e.status).toBe(404);
  expect(e.code).toBe("not_found");
  expect(e.message).toBe("x missing");
  expect(new ValidationError("v").status).toBe(400);
  expect(new ValidationError("v").code).toBe("validation_error");
  expect(new ConflictError("c").status).toBe(409);
  expect(new ConflictError("c").code).toBe("conflict");
  const o = new OutOfStockError("TEA-001");
  expect(o.status).toBe(409);
  expect(o.code).toBe("out_of_stock");
  expect(o.sku).toBe("TEA-001");
  expect(o.message).toBe("out of stock: TEA-001");
});

test("domain code throws typed errors", async () => {
  const catalog = new Catalog(parseProducts(SEED_CSV));
  expect(caught(() => catalog.require("NOPE"))).toBeInstanceOf(NotFoundError);
  const cart = new Cart(catalog);
  expect(caught(() => cart.addItem("TEA-001", 0))).toBeInstanceOf(ValidationError);
  expect(caught(() => cart.removeItem("TEA-001"))).toBeInstanceOf(NotFoundError);
  cart.applyDiscount({ kind: "fixed", code: "F", amount: 100 });
  expect(caught(() => cart.applyDiscount({ kind: "fixed", code: "F", amount: 100 }))).toBeInstanceOf(ConflictError);
  expect(caught(() => cart.applyDiscount({ kind: "percentage", code: "P", percent: 500 }))).toBeInstanceOf(ValidationError);
  expect(caught(() => parseProducts("sku,name,category,price,tags\nA,B,c,xx,"))).toBeInstanceOf(ValidationError);
  expect(caught(() => catalog.add(catalog.require("TEA-001")))).toBeInstanceOf(ConflictError);

  const inv = new Inventory();
  expect(caught(() => inv.setStock("A", -1))).toBeInstanceOf(ValidationError);
  await expect(inv.reserve("A", 0)).rejects.toBeInstanceOf(ValidationError);
  const orders = new OrderService(inv);
  await expect(orders.checkout(new Cart(catalog))).rejects.toBeInstanceOf(ValidationError);
  const c2 = new Cart(catalog);
  c2.addItem("TEA-001");
  const err = await orders.checkout(c2).catch((e) => e);
  expect(err).toBeInstanceOf(OutOfStockError);
  expect(err.sku).toBe("TEA-001");
});

let handle: (req: Request) => Promise<Response>;
const call = async (method: string, path: string, body?: unknown) => {
  const r = await handle(new Request(`http://test${path}`, { method, body: body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body) }));
  return { status: r.status, body: (await r.json()) as any };
};
beforeEach(() => {
  const deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) { deps.catalog.add(p); deps.inventory.setStock(p.sku, 1); }
  deps.catalog.add({ sku: "BOOM", name: "Boom", category: "x", price: 100, tags: [] });
  (deps.catalog as any).require = (sku: string) => { if (sku === "BOOM") throw new Error("secret internal detail"); return deps.catalog.get(sku); };
  handle = createServer(deps);
});

test("HTTP error mapping", async () => {
  expect(await call("GET", "/nope")).toEqual({ status: 404, body: { error: { code: "not_found", message: expect.any(String) } } });
  expect((await call("GET", "/products/NOPE")).body.error.code).toBe("not_found");
  expect((await call("GET", "/carts/zzz")).status).toBe(404);
  const { body: { id } } = await call("POST", "/carts");
  expect(await call("POST", `/carts/${id}/items`, { sku: "TEA-001", qty: -1 })).toEqual({ status: 400, body: { error: { code: "validation_error", message: "qty must be a positive integer" } } });
  expect((await call("POST", `/carts/${id}/items`, "{not json")).status).toBe(400);
  expect((await call("POST", `/carts/${id}/items`, { qty: 1 })).body.error.code).toBe("validation_error");
  expect((await call("POST", `/carts/${id}/checkout`)).body.error.code).toBe("validation_error");
  await call("POST", `/carts/${id}/items`, { sku: "TEA-001", qty: 2 });
  expect(await call("POST", `/carts/${id}/checkout`)).toEqual({ status: 409, body: { error: { code: "out_of_stock", message: "out of stock: TEA-001" } } });
  const boom = await call("POST", `/carts/${id}/items`, { sku: "BOOM" });
  expect(boom).toEqual({ status: 500, body: { error: { code: "internal", message: "internal error" } } });
});
