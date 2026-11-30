import { describe, expect, test } from "bun:test";
import { createSearchModule } from "../../src/search";
import { stem, tokenize } from "../../src/search/tokenizer";
import { allowedTypos, editDistance } from "../../src/search/typo";
import { caller, platform } from "./helpers";

describe("tokenizer", () => {
  test("folds diacritics, drops stop words, stems plurals", () => {
    expect(tokenize("Crème Brûlée with Biscuits")).toEqual(["creme", "brulee", "biscuit"]);
    expect(tokenize("Die Tassen und der Kessel")).toEqual(["tassen", "kessel"]);
    expect(stem("berries")).toBe("berry");
    expect(stem("glass")).toBe("glass");
  });
});

describe("typo distance", () => {
  test("counts transpositions as one edit and exits early", () => {
    expect(editDistance("ketlte", "kettle", 1)).toBe(1);
    expect(editDistance("kettle", "kettle", 1)).toBe(0);
    expect(editDistance("abcdef", "uvwxyz", 1)).toBe(2);
    expect(allowedTypos("tea")).toBe(0);
    expect(allowedTypos("kettle")).toBe(1);
    expect(allowedTypos("stoneware")).toBe(2);
  });
});

describe("search service", () => {
  test("ranks name matches above tag-only matches", () => {
    const m = createSearchModule(platform());
    const r = m.search({ q: "black" });
    expect(r.items.map((i) => i.sku)).toEqual(["TEA-002", "TEA-003"]);
    expect(r.items[0].score).toBeGreaterThan(r.items[1].score);
  });

  test("tolerates typos and offers didYouMean", () => {
    const r = createSearchModule(platform()).search({ q: "kettel" });
    expect(r.items.map((i) => i.sku)).toEqual(["KET-001"]);
    expect(r.didYouMean).toBe("kettle");
  });

  test("matches prefixes and requires every term", () => {
    const m = createSearchModule(platform());
    expect(m.search({ q: "ston" }).items.map((i) => i.sku)).toEqual(["MUG-001"]);
    expect(m.search({ q: "steel mug" }).items.map((i) => i.sku)).toEqual(["MUG-002"]);
  });

  test("searches descriptions and diacritics-insensitively", () => {
    const m = createSearchModule(platform(), { description: (sku) => (sku === "TEA-001" ? "Grassy Japanese sencha" : undefined) });
    expect(m.search({ q: "japanese" }).items.map((i) => i.sku)).toEqual(["TEA-001"]);
    expect(m.search({ q: "creme brulee" }).items.map((i) => i.sku)).toEqual(["CRM-001"]);
  });

  test("filters, sorts and reports inStock", () => {
    const m = createSearchModule(platform());
    const r = m.search({ category: "kitchen", sort: "price_desc" });
    expect(r.items.map((i) => i.sku)).toEqual(["KET-001", "MUG-002", "MUG-001"]);
    expect(r.items.find((i) => i.sku === "MUG-002")?.inStock).toBe(false);
    expect(m.search({ category: "kitchen", inStock: true }).total).toBe(2);
    expect(m.search({ minPrice: 400, maxPrice: 600 }).items.map((i) => i.sku).sort()).toEqual(["TEA-001", "TEA-003"]);
  });

  test("facets cover the text matches", () => {
    const r = createSearchModule(platform()).search({ q: "", tag: "steel" });
    expect(r.total).toBe(2);
    expect(r.facets.categories).toEqual([
      { value: "kitchen", count: 3 },
      { value: "tea", count: 3 },
      { value: "snacks", count: 2 },
    ]);
    expect(r.facets.price.map((b) => b.count)).toEqual([4, 3, 0, 1]);
  });

  test("reindexes when the catalog grows", () => {
    const p = platform();
    const m = createSearchModule(p);
    expect(m.search({ q: "matcha" }).total).toBe(0);
    p.deps.catalog.add({ sku: "TEA-009", name: "Matcha Powder", category: "tea", price: 1500, tags: [] });
    expect(m.search({ q: "matcha" }).items[0].sku).toBe("TEA-009");
  });

  test("suggests product names, then categories and tags", () => {
    const m = createSearchModule(platform());
    expect(m.suggest("tr")).toEqual([{ text: "Travel Mug", sku: "MUG-002" }, { text: "travel" }]);
    expect(m.suggest("mu").map((s) => s.sku)).toEqual(["MUG-001", "MUG-002"]);
    expect(m.suggest("  ")).toEqual([]);
  });
});

describe("search routes", () => {
  test("GET /api/search returns page, facets and validates params", async () => {
    const p = platform();
    const call = caller(p, createSearchModule(p).register);
    const res = await call("GET", "/api/search?q=tea&limit=2&sort=price_asc");
    const body = await res.json();
    expect(body.total).toBe(3);
    expect(body.items.map((i: { sku: string }) => i.sku)).toEqual(["TEA-002", "TEA-001"]);
    expect(body.limit).toBe(2);
    expect((await call("GET", "/api/search?sort=cheap")).status).toBe(400);
    expect((await call("GET", "/api/search?minPrice=4.5")).status).toBe(400);
  });

  test("GET /api/search/suggest", async () => {
    const p = platform();
    const call = caller(p, createSearchModule(p).register);
    const body = await (await call("GET", "/api/search/suggest?q=goose")).json();
    expect(body.suggestions).toEqual([{ text: "Gooseneck Kettle", sku: "KET-001" }]);
  });

  test("GET /api/products/:sku/info includes stock and related products", async () => {
    const p = platform();
    const call = caller(p, createSearchModule(p, { description: () => "Handmade." }).register);
    const body = await (await call("GET", "/api/products/MUG-001/info")).json();
    expect(body).toMatchObject({ sku: "MUG-001", description: "Handmade.", stock: 10, inStock: true });
    expect(body.related.map((r: { sku: string }) => r.sku)).toEqual(["KET-001", "MUG-002"]);
    expect((await call("GET", "/api/products/NOPE/info")).status).toBe(404);
  });
});
