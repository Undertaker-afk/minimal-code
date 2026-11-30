import { describe, expect, test } from "bun:test";
import { catalogSearch, parseCatalogQuery, resolveCatalog, serverParams } from "../../src/web/client/services/catalog-query";
import type { Product } from "../../src/web/client/types";

const P = (sku: string, name: string, category: string, price: number, tags: string[] = []): Product => ({ sku, name, category, price, tags });
const PRODUCTS = [
  P("TEA-001", "Green Tea", "tea", 450, ["green", "organic"]),
  P("TEA-002", "Black Tea", "tea", 390, ["black"]),
  P("MUG-001", "Stoneware Mug", "kitchen", 1200, ["ceramic"]),
  P("KET-001", "Gooseneck Kettle", "kitchen", 5400),
  P("CHO-001", "Dark Chocolate", "snacks", 280, ["vegan"]),
];

const query = (s: string, size = 12) => parseCatalogQuery(new URLSearchParams(s), size);

describe("parseCatalogQuery", () => {
  test("reads and sanitizes URL params", () => {
    expect(query("q=%20tea%20&category=tea&minPrice=100&maxPrice=abc&sort=bogus&page=0")).toEqual({
      q: "tea", category: "tea", minPrice: 100, maxPrice: undefined, sort: "relevance", page: 1, pageSize: 12,
    });
  });

  test("catalogSearch round-trips and omits defaults", () => {
    const q = query("category=tea&sort=price_desc&page=2");
    expect(catalogSearch(q)).toBe("?category=tea&sort=price_desc&page=2");
    expect(catalogSearch(query(""))).toBe("");
  });

  test("serverParams maps page to limit/offset", () => {
    expect(serverParams(query("q=mug&category=kitchen&minPrice=500&sort=name&page=3", 10)).toString()).toBe(
      "category=kitchen&minPrice=500&q=mug&sort=name&limit=10&offset=20",
    );
  });
});

describe("resolveCatalog with a plain Product[] (client-side mode)", () => {
  test("filters by category and price range", () => {
    const r = resolveCatalog(PRODUCTS, query("category=tea&minPrice=400"));
    expect(r.items.map((p) => p.sku)).toEqual(["TEA-001"]);
    expect(r.total).toBe(1);
  });

  test("text search matches name, tags and category case-insensitively", () => {
    expect(resolveCatalog(PRODUCTS, query("q=VEGAN")).items.map((p) => p.sku)).toEqual(["CHO-001"]);
    expect(resolveCatalog(PRODUCTS, query("q=kitchen")).total).toBe(2);
  });

  test("sorts by price and name", () => {
    expect(resolveCatalog(PRODUCTS, query("sort=price_asc")).items[0].sku).toBe("CHO-001");
    expect(resolveCatalog(PRODUCTS, query("sort=price_desc")).items[0].sku).toBe("KET-001");
    expect(resolveCatalog(PRODUCTS, query("sort=name")).items.map((p) => p.name)[0]).toBe("Black Tea");
  });

  test("paginates and clamps an out-of-range page", () => {
    const r = resolveCatalog(PRODUCTS, query("sort=name&page=9", 2));
    expect([r.page, r.pageCount, r.total]).toEqual([3, 3, 5]);
    expect(r.items.map((p) => p.sku)).toEqual(["MUG-001"]);
    expect(r.categories).toEqual(["kitchen", "snacks", "tea"]);
  });
});

describe("resolveCatalog with a server page", () => {
  test("uses items and total as-is", () => {
    const page = { items: [PRODUCTS[2], PRODUCTS[0]], total: 27, limit: 12, offset: 12 };
    const r = resolveCatalog(page, query("category=kitchen&sort=price_asc&page=2"));
    expect(r.items).toEqual(page.items);
    expect([r.total, r.page, r.pageCount]).toEqual([27, 2, 3]);
    expect(r.categories).toEqual(["kitchen", "tea"]);
  });
});
