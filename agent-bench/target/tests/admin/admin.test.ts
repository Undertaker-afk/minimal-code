import { describe, expect, test } from "bun:test";
import { createAdminModule } from "../../src/admin";
import { fnv1a, rolloutBucket } from "../../src/admin/flags";
import { admin, caller, customer, platform, staff } from "../search/helpers";

describe("feature flags", () => {
  test("FNV-1a matches the reference value and buckets are stable", () => {
    expect(fnv1a("")).toBe(0x811c9dc5);
    expect(fnv1a("a")).toBe(0xe40c292c);
    expect(rolloutBucket("x", "usr_1")).toBe(rolloutBucket("x", "usr_1"));
  });

  test("defaults, role targeting and percentage rollout", () => {
    const { flags } = createAdminModule(platform());
    expect(flags.evaluateAll()).toEqual({ express_shipping: true, promo_banner: true, recommendations: true, reviews: false });
    flags.set("reviews", { enabled: true, roles: ["staff"] }, "admin");
    expect(flags.isEnabled("reviews", { role: "customer" })).toBe(false);
    expect(flags.isEnabled("reviews", { role: "staff" })).toBe(true);
    flags.set("beta", { enabled: true, rollout: 30 }, "admin");
    const ids = Array.from({ length: 1000 }, (_, i) => `usr_${i}`);
    const on = ids.filter((id) => flags.isEnabled("beta", { id })).length;
    expect(on).toBeGreaterThan(220);
    expect(on).toBeLessThan(380);
    expect(flags.isEnabled("beta", {})).toBe(false);
    expect(() => flags.set("Bad Key", { enabled: true }, "admin")).toThrow("snake_case");
  });
});

describe("settings", () => {
  test("typed defaults, validation is all-or-nothing", () => {
    const { settings } = createAdminModule(platform());
    expect(settings.get("checkout.freeShippingThreshold")).toBe(5000);
    expect(() => settings.update({ "shop.name": "Teahouse", "shop.supportEmail": "nope" }, "admin")).toThrow("shop.supportEmail");
    expect(settings.get("shop.name")).toBe("shopkeep");
    expect(() => settings.update({ "shop.colour": "red" }, "admin")).toThrow("unknown setting");
    settings.update({ "shop.name": "Teahouse", "orders.lowStockThreshold": 3 }, "admin");
    expect(settings.publicView()).toEqual({ shopName: "Teahouse", supportEmail: "support@shopkeep.example", freeShippingThreshold: 5000 });
  });
});

describe("audit log", () => {
  test("records bus events and explicit entries, filters newest first", () => {
    const p = platform();
    const { audit, flags } = createAdminModule(p);
    p.bus.emit("payment.succeeded", { paymentId: "pay_1", orderId: "o1", amount: 900, method: "card", at: "2026-01-05T08:00:00.000Z" });
    flags.set("promo_banner", { enabled: false }, "admin@shop.test");
    audit.record({ actor: "staff@shop.test", action: "order.note", target: "o1", details: { note: "gift" } });
    expect(audit.query().map((e) => e.action)).toEqual(["order.note", "flag.changed", "payment.succeeded"]);
    expect(audit.query({ actor: "admin@shop.test" })[0]).toMatchObject({ target: "promo_banner", details: { enabled: false } });
    expect(audit.query({ action: "payment." })).toHaveLength(1);
    expect(audit.query({ from: new Date("2026-01-05T08:30:00Z") })).toHaveLength(2);
  });

  test("keeps only the most recent entries", () => {
    const p = platform();
    const { audit } = createAdminModule(p);
    for (let i = 0; i < 10_005; i++) audit.record({ actor: "a", action: "x", target: String(i) });
    const all = audit.query();
    expect(all).toHaveLength(10_000);
    expect(all.at(-1)?.target).toBe("5");
  });
});

describe("admin routes", () => {
  test("public flags and settings", async () => {
    const p = platform();
    const call = caller(p, createAdminModule(p).register);
    expect((await (await call("GET", "/api/flags")).json()).flags.reviews).toBe(false);
    expect(await (await call("GET", "/api/settings/public")).json()).toMatchObject({ shopName: "shopkeep", freeShippingThreshold: 5000 });
  });

  test("staff may read, only admins may write", async () => {
    const p = platform();
    const call = caller(p, createAdminModule(p).register);
    expect((await call("GET", "/api/admin/flags", { principal: customer })).status).toBe(403);
    expect((await call("GET", "/api/admin/flags", { principal: staff })).status).toBe(200);
    expect((await call("PUT", "/api/admin/flags/reviews", { body: { enabled: true }, principal: staff })).status).toBe(403);
    expect((await call("PATCH", "/api/admin/settings", { body: { "shop.name": "X" }, principal: staff })).status).toBe(403);
    const put = await call("PUT", "/api/admin/flags/reviews", { body: { enabled: true, rollout: 100 }, principal: admin });
    expect(await put.json()).toMatchObject({ key: "reviews", enabled: true });
    expect((await call("PUT", "/api/admin/flags/reviews", { body: { enabled: "yes" }, principal: admin })).status).toBe(400);
    const patch = await call("PATCH", "/api/admin/settings", { body: { "checkout.freeShippingThreshold": 3900 }, principal: admin });
    expect((await patch.json()).settings["checkout.freeShippingThreshold"]).toBe(3900);
    expect((await call("PATCH", "/api/admin/settings", { body: { "checkout.freeShippingThreshold": -1 }, principal: admin })).status).toBe(400);
  });

  test("audit route paginates and filters", async () => {
    const p = platform();
    const call = caller(p, createAdminModule(p).register);
    await call("PUT", "/api/admin/flags/reviews", { body: { enabled: true }, principal: admin });
    await call("PATCH", "/api/admin/settings", { body: { "shop.name": "Y" }, principal: admin });
    const page = await (await call("GET", "/api/admin/audit?actor=admin@shop.test&limit=1", { principal: staff })).json();
    expect(page).toMatchObject({ total: 2, limit: 1, offset: 0 });
    expect(page.items[0].action).toBe("settings.changed");
    expect((await call("GET", "/api/admin/audit?from=yesterday", { principal: staff })).status).toBe(400);
  });
});
