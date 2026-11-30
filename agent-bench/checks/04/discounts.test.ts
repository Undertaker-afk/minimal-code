import { expect, test } from "bun:test";
import { applyDiscounts, type CartLine } from "../../src/discounts";

const lines: CartLine[] = [
  { sku: "A", category: "tea", unitPrice: 1000, qty: 2 },
  { sku: "B", category: "kitchen", unitPrice: 500, qty: 1 },
]; // subtotal 2500

test("fixed discount applies when subtotal equals minSubtotal", () => {
  expect(applyDiscounts(lines, [{ kind: "fixed", code: "F", amount: 300, minSubtotal: 2500 }])).toEqual({ subtotal: 2500, discount: 300, total: 2200 });
  expect(applyDiscounts(lines, [{ kind: "fixed", code: "F", amount: 300, minSubtotal: 2501 }])).toEqual({ subtotal: 2500, discount: 0, total: 2500 });
});

test("total never below zero and discount is capped", () => {
  expect(applyDiscounts(lines, [{ kind: "fixed", code: "BIG", amount: 4000 }])).toEqual({ subtotal: 2500, discount: 2500, total: 0 });
  expect(
    applyDiscounts(lines, [
      { kind: "percentage", code: "P", percent: 80 },
      { kind: "fixed", code: "F", amount: 1000 },
    ]),
  ).toEqual({ subtotal: 2500, discount: 2500, total: 0 });
});

test("order of discounts in the list does not matter", () => {
  const a = applyDiscounts(lines, [{ kind: "fixed", code: "F", amount: 100 }, { kind: "percentage", code: "P", percent: 10 }]);
  const b = applyDiscounts(lines, [{ kind: "percentage", code: "P", percent: 10 }, { kind: "fixed", code: "F", amount: 100 }]);
  expect(a).toEqual({ subtotal: 2500, discount: 350, total: 2150 });
  expect(b).toEqual(a);
});

test("empty cart", () => {
  expect(applyDiscounts([], [{ kind: "fixed", code: "F", amount: 100 }])).toEqual({ subtotal: 0, discount: 0, total: 0 });
});
