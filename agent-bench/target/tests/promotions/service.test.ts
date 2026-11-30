import { describe, expect, test } from "bun:test";
import { createPromotionsModule } from "../../src/promotions";
import { conditionSchema } from "../../src/promotions/validation";
import { setup } from "./helpers";

const lines = [{ sku: "MUG-1", category: "kitchen", unitPrice: 1200, qty: 2 }];

function placed(p: ReturnType<typeof setup>["p"], orderId: string, couponCodes: string[], customerId = "cus_1") {
  p.bus.emit("order.placed", {
    orderId, customerId, email: "ann@example.com", name: "Ann", country: "DE", lines,
    goodsTotal: 2400, shipping: 0, grandTotal: 2400, couponCodes, at: p.clock.now().toISOString(),
  });
}

describe("promotions service", () => {
  test("resolveCode maps actions to core discounts", () => {
    const { p } = setup();
    const m = createPromotionsModule(p);
    m.service.createPromotion({ id: "pct", title: "10% tea", action: { type: "percent_off", percent: 10, category: "tea" }, requiresCoupon: true });
    m.service.createPromotion({ id: "fix", title: "€5 off", condition: { type: "min_subtotal", amount: 3000 }, action: { type: "amount_off", amount: 500 }, requiresCoupon: true });
    m.service.createPromotion({ id: "ship", title: "Free shipping", action: { type: "free_shipping" }, requiresCoupon: true });
    m.coupons.create("pct", "tea10");
    m.coupons.create("fix", "FIVE");
    m.coupons.create("ship", "SHIPFREE");
    expect(m.resolveCode("TEA10")).toMatchObject({ code: "TEA10", discount: { kind: "percentage", code: "TEA10", percent: 10, category: "tea" } });
    expect(m.resolveCode("five")).toMatchObject({ discount: { kind: "fixed", amount: 500, minSubtotal: 2999 } });
    expect(m.resolveCode("shipfree")).toMatchObject({ freeShipping: true });
    expect(() => m.resolveCode("NOPE")).toThrow("unknown code");
  });

  test("expired codes are rejected", () => {
    const { p, clock } = setup();
    const m = createPromotionsModule(p);
    m.service.createPromotion({ id: "jan", title: "January", action: { type: "amount_off", amount: 100 }, schedule: { endsAt: "2026-02-01T00:00:00Z" } });
    m.coupons.create("jan", "JAN");
    expect(m.resolveCode("JAN").title).toBe("January");
    clock.set("2026-02-02T00:00:00Z");
    expect(() => m.resolveCode("JAN")).toThrow("expired");
  });

  test("single-use batch codes are redeemed on order.placed", () => {
    const { p } = setup();
    const m = createPromotionsModule(p);
    m.service.createPromotion({ id: "vip", title: "VIP", action: { type: "percent_off", percent: 15 } });
    const batch = m.coupons.createBatch("vip", 20, "vip");
    expect(new Set(batch.map((c) => c.code)).size).toBe(20);
    expect(batch[0].code).toMatch(/^VIP-[A-Z2-9]{8}$/);
    placed(p, "o1", [batch[0].code]);
    expect(() => m.resolveCode(batch[0].code)).toThrow("already been used");
    expect(m.resolveCode(batch[1].code).title).toBe("VIP");
  });

  test("total and per-customer limits", () => {
    const { p } = setup();
    const m = createPromotionsModule(p);
    m.service.createPromotion({ id: "lim", title: "Limited", action: { type: "amount_off", amount: 200 }, limits: { total: 2, perCustomer: 1 } });
    m.coupons.create("lim", "LIMIT");
    placed(p, "o1", ["LIMIT"], "cus_1");
    expect(() => m.resolveCode("LIMIT", "cus_1")).toThrow("per customer");
    expect(m.resolveCode("LIMIT", "cus_2").code).toBe("LIMIT");
    placed(p, "o2", ["LIMIT"], "cus_2");
    expect(() => m.resolveCode("LIMIT", "cus_3")).toThrow("fully redeemed");
  });

  test("isFreeShipping uses thresholds, segments and coupons", () => {
    const { p } = setup();
    const m = createPromotionsModule(p, { customerContext: (id) => (id === "cus_vip" ? { segment: "vip", orderCount: 4 } : { orderCount: 0 }) });
    m.service.createPromotion({ title: "Free over €50", condition: { type: "min_subtotal", amount: 5000 }, action: { type: "free_shipping" } });
    m.service.createPromotion({ title: "VIP ships free", condition: { type: "customer_segment", segment: "vip" }, action: { type: "free_shipping" } });
    const input = { lines, goodsTotal: 2400, country: "DE", couponCodes: [] };
    expect(m.isFreeShipping(input)).toBe(false);
    expect(m.isFreeShipping({ ...input, customerId: "cus_vip" })).toBe(true);
    expect(m.isFreeShipping({ ...input, lines: [{ ...lines[0], qty: 5 }] })).toBe(true);
  });

  test("offers report savings and the next threshold", () => {
    const { p } = setup();
    const m = createPromotionsModule(p);
    m.service.createPromotion({ title: "Free over €50", condition: { type: "min_subtotal", amount: 5000 }, action: { type: "free_shipping" } });
    m.service.createPromotion({ title: "Kitchen week", action: { type: "percent_off", percent: 10, category: "kitchen" }, stackable: true });
    const r = m.service.offers({ lines });
    expect(r.offers).toEqual([{ id: "promo_2", title: "Kitchen week", description: "10% off kitchen", savings: 240 }]);
    expect(r.freeShipping).toBe(false);
    expect(r.nextThreshold).toEqual({ amount: 2600, reward: "free shipping" });
  });

  test("condition schema validates nested rules", () => {
    const good = conditionSchema.parse({ type: "all", conditions: [{ type: "first_order" }, { type: "not", condition: { type: "sku_qty", sku: "A", minQty: 2 } }] });
    expect(good.ok).toBe(true);
    const bad = conditionSchema.parse({ type: "any", conditions: [{ type: "min_subtotal", amount: -1 }, { type: "bogus" }] });
    expect(bad.ok).toBe(false);
    if (!bad.ok) expect(bad.error.map((i) => i.path)).toEqual(["conditions[0].amount", "conditions[1].type"]);
  });
});
