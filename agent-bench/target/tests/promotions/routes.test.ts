import { describe, expect, test } from "bun:test";
import { Router } from "../../src/http/router";
import { createPromotionsModule } from "../../src/promotions";
import { call, customer, setup, staff } from "./helpers";

function app() {
  const { p, clock } = setup();
  const m = createPromotionsModule(p);
  const router = new Router();
  m.register(router);
  return { p, clock, m, router };
}

describe("promotion routes", () => {
  test("admin creates a promotion, generates coupons, customer looks one up", async () => {
    const { p, router } = app();
    const res = await call(router, p, "POST", "/api/admin/promotions", {
      id: "spring", title: "Spring sale", action: { type: "percent_off", percent: 20 }, requiresCoupon: true,
    }, staff);
    expect(res.status).toBe(201);
    expect(res.body).toMatchObject({ id: "spring", active: true, redemptions: 0 });
    const batch = await call(router, p, "POST", "/api/admin/promotions/spring/coupons", { count: 3, prefix: "spr" }, staff);
    expect(batch.status).toBe(201);
    expect(batch.body.codes).toHaveLength(3);
    const lookup = await call(router, p, "GET", `/api/promotions/codes/${batch.body.codes[0].toLowerCase()}`, undefined, customer);
    expect(lookup.status).toBe(200);
    expect(lookup.body).toEqual({ code: batch.body.codes[0], title: "Spring sale", discount: { kind: "percentage", code: batch.body.codes[0], percent: 20 } });
  });

  test("deactivated promotion codes return 404 with a message", async () => {
    const { p, router, m } = app();
    m.service.createPromotion({ id: "xmas", title: "X", action: { type: "free_shipping" } });
    m.coupons.create("xmas", "SHIPX");
    const patch = await call(router, p, "PATCH", "/api/admin/promotions/xmas", { active: false }, staff);
    expect(patch.body.active).toBe(false);
    const res = await call(router, p, "GET", "/api/promotions/codes/SHIPX");
    expect(res.status).toBe(404);
    expect(res.body.error).toContain("not active");
  });

  test("admin routes require staff and validate input", async () => {
    const { p, router } = app();
    expect((await call(router, p, "GET", "/api/admin/promotions")).status).toBe(401);
    expect((await call(router, p, "GET", "/api/admin/promotions", undefined, customer)).status).toBe(403);
    const bad = await call(router, p, "POST", "/api/admin/promotions", { title: "", action: { type: "mystery" } }, staff);
    expect(bad.status).toBe(400);
    expect(bad.body.issues.map((i: { path: string }) => i.path)).toEqual(["title", "action.type"]);
    expect((await call(router, p, "PATCH", "/api/admin/promotions/nope", { active: true }, staff)).status).toBe(404);
  });

  test("offers endpoint prices lines from the catalog", async () => {
    const { p, router, m } = app();
    m.service.createPromotion({ title: "Free over €50", condition: { type: "min_subtotal", amount: 5000 }, action: { type: "free_shipping" } });
    m.service.createPromotion({ title: "Tea 20%", action: { type: "percent_off", percent: 20, category: "tea" }, requiresCoupon: true });
    m.coupons.create("promo_2", "TEA20");
    const res = await call(router, p, "POST", "/api/promotions/offers", { lines: [{ sku: "TEA-1", qty: 2 }, { sku: "KET-1", qty: 1 }], couponCodes: ["TEA20", "BOGUS"] });
    expect(res.status).toBe(200);
    expect(res.body.freeShipping).toBe(true);
    expect(res.body.offers.find((o: { title: string }) => o.title === "Tea 20%").savings).toBe(180);
    expect(res.body.nextThreshold).toBeUndefined();
    const unknown = await call(router, p, "POST", "/api/promotions/offers", { lines: [{ sku: "NOPE", qty: 1 }] });
    expect(unknown.status).toBe(400);
  });
});
