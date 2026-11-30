import { describe, expect, test } from "bun:test";
import { evaluateCondition } from "../../src/promotions/conditions";
import { PromotionEngine } from "../../src/promotions/engine";
import { isWithinSchedule } from "../../src/promotions/schedule";
import type { PromoContext, Promotion } from "../../src/promotions/types";

const ctx = (over: Partial<PromoContext> = {}): PromoContext => ({
  lines: [
    { sku: "TEA-1", category: "tea", unitPrice: 450, qty: 4 },
    { sku: "MUG-1", category: "kitchen", unitPrice: 1200, qty: 1 },
  ],
  subtotal: 3000,
  now: new Date("2026-01-05T09:00:00Z"),
  orderCount: 0,
  ...over,
});

const promo = (over: Partial<Promotion>): Promotion => ({
  id: "p",
  title: "P",
  description: "",
  action: { type: "percent_off", percent: 10 },
  priority: 0,
  stackable: false,
  active: true,
  requiresCoupon: false,
  limits: {},
  createdAt: "2026-01-01T00:00:00Z",
  ...over,
});

describe("conditions", () => {
  test("leaf conditions", () => {
    expect(evaluateCondition({ type: "min_subtotal", amount: 3000 }, ctx())).toBe(true);
    expect(evaluateCondition({ type: "min_subtotal", amount: 3001 }, ctx())).toBe(false);
    expect(evaluateCondition({ type: "category_in_cart", category: "tea" }, ctx())).toBe(true);
    expect(evaluateCondition({ type: "sku_qty", sku: "TEA-1", minQty: 5 }, ctx())).toBe(false);
    expect(evaluateCondition({ type: "customer_segment", segment: "vip" }, ctx({ segment: "vip" }))).toBe(true);
  });

  test("first order needs a known customer without orders", () => {
    expect(evaluateCondition({ type: "first_order" }, ctx())).toBe(false);
    expect(evaluateCondition({ type: "first_order" }, ctx({ customerId: "c", orderCount: 0 }))).toBe(true);
    expect(evaluateCondition({ type: "first_order" }, ctx({ customerId: "c", orderCount: 2 }))).toBe(false);
  });

  test("all / any / not combinators", () => {
    const tea = { type: "category_in_cart", category: "tea" } as const;
    const coffee = { type: "category_in_cart", category: "coffee" } as const;
    expect(evaluateCondition({ type: "all", conditions: [tea, coffee] }, ctx())).toBe(false);
    expect(evaluateCondition({ type: "any", conditions: [tea, coffee] }, ctx())).toBe(true);
    expect(evaluateCondition({ type: "not", condition: coffee }, ctx())).toBe(true);
  });
});

describe("schedule", () => {
  test("date window, weekdays and hours (UTC)", () => {
    const mon9 = new Date("2026-01-05T09:00:00Z");
    expect(isWithinSchedule({ startsAt: "2026-01-06T00:00:00Z" }, mon9)).toBe(false);
    expect(isWithinSchedule({ endsAt: "2026-01-05T09:00:00Z" }, mon9)).toBe(false);
    expect(isWithinSchedule({ weekdays: [1, 2] }, mon9)).toBe(true);
    expect(isWithinSchedule({ weekdays: [6, 0] }, mon9)).toBe(false);
    expect(isWithinSchedule({ hours: { from: 8, to: 10 } }, mon9)).toBe(true);
    expect(isWithinSchedule({ hours: { from: 22, to: 10 } }, mon9)).toBe(true);
    expect(isWithinSchedule({ hours: { from: 10, to: 22 } }, mon9)).toBe(false);
  });
});

describe("engine", () => {
  test("best non-stackable discount wins; stackable and free shipping add up", () => {
    const e = new PromotionEngine();
    e.add(promo({ id: "ten", action: { type: "percent_off", percent: 10 } }));
    e.add(promo({ id: "fiver", action: { type: "amount_off", amount: 500 } }));
    e.add(promo({ id: "ship", action: { type: "free_shipping" } }));
    e.add(promo({ id: "kitchen", action: { type: "percent_off", percent: 50, category: "kitchen" }, stackable: true, priority: 5 }));
    const applied = e.evaluate(ctx());
    expect(applied.map((a) => a.promotion.id).sort()).toEqual(["fiver", "kitchen", "ship"]);
    expect(applied.find((a) => a.promotion.id === "kitchen")!.savings).toBe(600);
    expect(applied.some((a) => a.freeShipping)).toBe(true);
  });

  test("inactive, out-of-schedule and coupon-only promotions are skipped", () => {
    const e = new PromotionEngine();
    e.add(promo({ id: "off", active: false }));
    e.add(promo({ id: "later", schedule: { startsAt: "2027-01-01T00:00:00Z" } }));
    e.add(promo({ id: "coupon", requiresCoupon: true }));
    expect(e.evaluate(ctx())).toEqual([]);
    expect(e.evaluate(ctx(), [{ promotionId: "coupon", code: "X" }])[0].code).toBe("X");
  });

  test("combined savings never exceed the subtotal", () => {
    const e = new PromotionEngine();
    e.add(promo({ id: "a", action: { type: "amount_off", amount: 2500 }, stackable: true, priority: 2 }));
    e.add(promo({ id: "b", action: { type: "amount_off", amount: 2500 }, stackable: true, priority: 1 }));
    const applied = e.evaluate(ctx());
    expect(applied.map((a) => a.savings)).toEqual([2500, 500]);
  });
});
