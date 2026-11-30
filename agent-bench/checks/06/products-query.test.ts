import { beforeEach, expect, test } from "bun:test";
import { parseProducts } from "../../src/csv";
import { SEED_CSV } from "../../src/seed";
import { createDeps, createServer } from "../../src/server";

let handle: (req: Request) => Promise<Response>;
const get = async (path: string) => {
  const r = await handle(new Request(`http://test${path}`));
  return { status: r.status, body: (await r.json()) as any };
};

beforeEach(() => {
  const deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) deps.catalog.add(p);
  handle = createServer(deps);
});

test("default listing is paginated", async () => {
  const { status, body } = await get("/products");
  expect(status).toBe(200);
  expect(body.total).toBe(8);
  expect(body.limit).toBe(20);
  expect(body.offset).toBe(0);
  expect(body.items).toHaveLength(8);
  expect(body.items[0].sku).toBe("TEA-001");
});

test("filters by category and price range (cents, inclusive)", async () => {
  const { body } = await get("/products?category=kitchen&minPrice=1200&maxPrice=1999");
  expect(body.items.map((p: any) => p.sku)).toEqual(["MUG-001", "MUG-002"]);
  expect(body.total).toBe(2);
});

test("q searches name and tags", async () => {
  const { body } = await get("/products?q=steel&sort=price_asc");
  expect(body.items.map((p: any) => p.sku)).toEqual(["MUG-002", "KET-001"]);
});

test("sorting", async () => {
  const desc = await get("/products?sort=price_desc&limit=3");
  expect(desc.body.items.map((p: any) => p.sku)).toEqual(["KET-001", "MUG-002", "MUG-001"]);
  expect(desc.body.total).toBe(8);
  const name = await get("/products?sort=name&category=snacks");
  expect(name.body.items.map((p: any) => p.name)).toEqual(["Dark Chocolate", "Milk Chocolate"]);
});

test("limit and offset", async () => {
  const { body } = await get("/products?sort=price_asc&limit=2&offset=1");
  expect(body.items.map((p: any) => p.sku)).toEqual(["CHO-001", "TEA-002"]);
  expect(body.limit).toBe(2);
  expect(body.offset).toBe(1);
  expect(body.total).toBe(8);
  const past = await get("/products?offset=50");
  expect(past.body.items).toEqual([]);
});

test.each([
  "/products?limit=0",
  "/products?limit=101",
  "/products?limit=abc",
  "/products?offset=-1",
  "/products?minPrice=1.5",
  "/products?maxPrice=x",
  "/products?minPrice=500&maxPrice=100",
  "/products?sort=random",
])("400 for %s", async (path) => {
  const { status, body } = await get(path);
  expect(status).toBe(400);
  expect(typeof body.error === "string" || typeof body.error?.message === "string").toBe(true);
});

test("single product route still works", async () => {
  expect((await get("/products/TEA-002")).body.name).toBe("Black Tea");
  expect((await get("/products/NOPE")).status).toBe(404);
});
