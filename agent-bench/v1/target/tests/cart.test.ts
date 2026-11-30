import { beforeEach, describe, expect, test } from "bun:test";
import { Cart } from "../src/cart";
import { Catalog } from "../src/catalog";
import { parseProducts } from "../src/csv";
import { SEED_CSV } from "../src/seed";

let catalog: Catalog;
beforeEach(() => {
  catalog = new Catalog(parseProducts(SEED_CSV));
});

describe("cart", () => {
  test("adds and merges lines", () => {
    const cart = new Cart(catalog);
    cart.addItem("TEA-001", 2);
    cart.addItem("TEA-001");
    cart.addItem("MUG-001");
    expect(cart.items()).toHaveLength(2);
    expect(cart.calcualteTotals()).toEqual({ subtotal: 3 * 450 + 1200, discount: 0, total: 2550 });
  });

  test("unknown sku throws", () => {
    expect(() => new Cart(catalog).addItem("NOPE")).toThrow(/unknown product/);
  });

  test("percentage discount on category", () => {
    const cart = new Cart(catalog);
    cart.addItem("TEA-001", 2); // 900
    cart.addItem("MUG-001"); // 1200
    cart.applyDiscount({ kind: "percentage", code: "TEA10", percent: 10, category: "tea" });
    expect(cart.calcualteTotals()).toEqual({ subtotal: 2100, discount: 90, total: 2010 });
  });

  test("same code twice is rejected", () => {
    const cart = new Cart(catalog);
    cart.applyDiscount({ kind: "fixed", code: "FIVE", amount: 500 });
    expect(() => cart.applyDiscount({ kind: "fixed", code: "FIVE", amount: 500 })).toThrow(/already applied/);
  });
});
