import { describe, expect, test } from "bun:test";
import { customer, placed, setup, staff } from "./helpers";

describe("analytics routes", () => {
  test("POST /api/analytics/events is public and returns 202 with counts", async () => {
    const { call, analytics } = setup();
    const res = await call("POST", "/api/analytics/events", { body: { events: [{ type: "page_view", sessionId: "s1", path: "/" }, { type: "nope", sessionId: "s1" }] } });
    expect(res.status).toBe(202);
    expect(res.body).toMatchObject({ accepted: 1, rejected: 1 });
    expect(analytics.events.size).toBe(1);
  });

  test("events from signed-in callers carry the customer id", async () => {
    const { call, analytics } = setup();
    await call("POST", "/api/analytics/events", { body: { events: [{ type: "page_view", sessionId: "s1" }] }, principal: customer });
    expect(analytics.events.query()[0].customerId).toBe("cus_1");
  });

  test("summary requires staff", async () => {
    const { call } = setup();
    expect((await call("GET", "/api/admin/analytics/summary")).status).toBe(401);
    expect((await call("GET", "/api/admin/analytics/summary", { principal: customer })).status).toBe(403);
  });

  test("summary aggregates orders, conversion, funnel, top products and daily rows", async () => {
    const { call, p } = setup();
    await call("POST", "/api/analytics/events", {
      principal: customer,
      body: { events: [
        { type: "page_view", sessionId: "s1", at: "2026-01-07T11:00:00Z" },
        { type: "product_view", sessionId: "s1", sku: "TEA-1", at: "2026-01-07T11:01:00Z" },
        { type: "add_to_cart", sessionId: "s1", sku: "TEA-1", at: "2026-01-07T11:02:00Z" },
        { type: "checkout_start", sessionId: "s1", at: "2026-01-07T11:30:00Z" },
      ] },
    });
    await call("POST", "/api/analytics/events", { body: { events: [{ type: "page_view", sessionId: "s2", at: "2026-01-06T09:00:00Z" }] } });
    p.bus.emit("order.placed", placed({ customerId: "cus_1" }));
    const { status, body } = await call("GET", "/api/admin/analytics/summary?from=2026-01-05&to=2026-01-07", { principal: staff });
    expect(status).toBe(200);
    expect(body).toMatchObject({ range: { from: "2026-01-05", to: "2026-01-07" }, orders: 1, revenue: 2290, aov: 2290, conversionRate: 0.5 });
    expect(body.funnel.map((s: any) => s.sessions)).toEqual([2, 1, 1, 1, 1]);
    expect(body.topProducts).toEqual([{ sku: "TEA-1", name: "Sencha", views: 1, units: 2, revenue: 1800 }]);
    expect(body.daily).toEqual([
      { day: "2026-01-05", orders: 0, revenue: 0, sessions: 0 },
      { day: "2026-01-06", orders: 0, revenue: 0, sessions: 1 },
      { day: "2026-01-07", orders: 1, revenue: 2290, sessions: 1 },
    ]);
  });

  test("summary validates the range", async () => {
    const { call } = setup();
    expect((await call("GET", "/api/admin/analytics/summary?from=2026-02-01&to=2026-01-01", { principal: staff })).status).toBe(400);
    expect((await call("GET", "/api/admin/analytics/summary?from=2026-13-01", { principal: staff })).status).toBe(400);
  });

  test("cohorts route returns the requested number of weeks", async () => {
    const { call, p } = setup();
    p.bus.emit("order.placed", placed({ customerId: "cus_1", at: "2026-01-05T10:00:00Z" }));
    const res = await call("GET", "/api/admin/analytics/cohorts?weeks=3", { principal: staff });
    expect(res.status).toBe(200);
    expect(res.body.cohorts.map((c: any) => [c.cohort, c.size])).toEqual([["2025-12-22", 0], ["2025-12-29", 0], ["2026-01-05", 1]]);
    expect((await call("GET", "/api/admin/analytics/cohorts?weeks=0", { principal: staff })).status).toBe(400);
  });
});
