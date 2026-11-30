import { expect, test } from "bun:test";
import { parseProducts } from "../src/csv";
import { SEED_CSV } from "../src/seed";

test("parses seed csv", () => {
  const ps = parseProducts(SEED_CSV);
  expect(ps).toHaveLength(8);
  expect(ps[0]).toEqual({ sku: "TEA-001", name: "Green Tea", category: "tea", price: 450, tags: ["green", "organic"] });
  expect(ps[7].tags).toEqual([]);
});

test("rejects bad price", () => {
  expect(() => parseProducts("sku,name,category,price,tags\nX,Y,z,abc,")).toThrow(/invalid price/);
});

test("rejects missing column", () => {
  expect(() => parseProducts("sku,name,price\nX,Y,1")).toThrow(/missing column: category/);
});
