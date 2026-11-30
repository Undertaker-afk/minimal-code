import { beforeAll, expect, test } from "bun:test";
import { parseProducts } from "../../src/csv";
import { createFetchHandler } from "../../src/main";
import { SEED_CSV } from "../../src/seed";
import { createDeps } from "../../src/server";

let handle: (req: Request) => Promise<Response>;
beforeAll(async () => {
  const deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) deps.catalog.add(p);
  handle = await createFetchHandler(deps);
});
const get = (path: string) => handle(new Request(`http://shop.test${path}`));

test("serves the storefront shell with a strict CSP", async () => {
  for (const path of ["/", "/shop", "/shop/p/TEA-001", "/order/o1", "/admin/orders"]) {
    const res = await get(path);
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toContain("text/html");
    expect(res.headers.get("content-security-policy")).toContain("default-src 'self'");
    expect(res.headers.get("content-security-policy")).not.toContain("unsafe-inline");
  }
  const html = await (await get("/")).text();
  expect(html).toContain('src="/assets/app.js"');
  expect(html).not.toMatch(/<script>(?!<)/);
});

test("serves bundled assets", async () => {
  const js = await get("/assets/app.js");
  expect(js.headers.get("content-type")).toContain("javascript");
  expect((await js.text()).length).toBeGreaterThan(1000);
  expect((await get("/assets/app.css")).headers.get("content-type")).toContain("text/css");
});

test("API paths still reach the JSON API", async () => {
  const products = await get("/products");
  expect(products.headers.get("content-type")).toContain("application/json");
  const body = await products.json();
  expect(Array.isArray(body) ? body.length : body.total).toBe(8);
  expect((await get("/orders/o999")).status).toBe(404);
  expect((await get("/api/flags")).status).toBe(200);
});
