import { describe, expect, test } from "bun:test";
import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import { createNotificationsModule } from "../../src/notifications";
import { createPlatform } from "../../src/platform/platform";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";

const staff: Principal = { userId: "u1", email: "staff@shop.test", role: "staff", sessionId: "s1" };
const ann: Principal = { userId: "u2", email: "ann@example.com", role: "customer", customerId: "cus_1", sessionId: "s2" };

function setup() {
  const clock = new ManualClock("2026-01-05T09:00:00Z");
  const p = createPlatform(createDeps(), { clock });
  const m = createNotificationsModule(p, { contact: (id) => (id === "cus_1" ? { phone: "+49151000000" } : undefined) });
  const router = new Router();
  m.register(router);
  const call = async (method: string, path: string, body?: unknown, principal?: Principal) => {
    const url = new URL(`http://shop.test${path}`);
    const req = new Request(url, { method, body: body === undefined ? undefined : JSON.stringify(body) });
    const res = (await router.handle({ req, url, query: url.searchParams, deps: p.deps, requestId: "t", principal }))!;
    return { status: res.status, body: await res.json() };
  };
  return { p, m, clock, call };
}

function placeOrder(p: ReturnType<typeof setup>["p"], orderId = "o_1") {
  p.bus.emit("order.placed", {
    orderId, customerId: "cus_1", email: "ann@example.com", name: "Ann", country: "DE",
    lines: [{ sku: "TEA-1", category: "tea", unitPrice: 450, qty: 2 }], goodsTotal: 900, shipping: 490, grandTotal: 1390,
    couponCodes: [], at: p.clock.now().toISOString(),
  });
}

describe("notification dispatch", () => {
  test("order lifecycle produces confirmation, receipt and shipment mails", async () => {
    const { p, m } = setup();
    p.bus.emit("customer.registered", { customerId: "cus_1", email: "ann@example.com", name: "Ann", at: p.clock.now().toISOString() });
    placeOrder(p);
    p.bus.emit("payment.succeeded", { paymentId: "pay_1", orderId: "o_1", amount: 1390, method: "card", at: p.clock.now().toISOString() });
    p.bus.emit("shipment.created", { shipmentId: "sh_1", orderId: "o_1", carrier: "DHL", trackingNumber: "JD0001", at: p.clock.now().toISOString() });
    await p.bus.drain();
    expect(m.outbox.list().map((x) => x.template)).toEqual(["welcome", "order_confirmation", "payment_receipt", "shipment_sent"]);
    expect(m.outbox.list().every((x) => x.channel === "email")).toBe(true);
    await m.outbox.process(p.clock.now());
    expect(m.transports.email.delivered[2].body).toContain("€13.90 by card");
  });

  test("preferences: order updates off suppresses order mails, sms opt-in adds sms", () => {
    const { p, m } = setup();
    m.preferences.set("ann@example.com", { sms: true });
    placeOrder(p, "o_1");
    expect(m.outbox.list().map((x) => `${x.channel}:${x.to}`)).toEqual(["email:ann@example.com", "sms:+49151000000"]);
    m.preferences.set("ANN@example.com", { orderUpdates: false });
    placeOrder(p, "o_2");
    expect(m.outbox.list()).toHaveLength(2);
  });

  test("customer.erased purges messages and preferences, then confirms", () => {
    const { p, m } = setup();
    m.preferences.set("ann@example.com", { sms: true, marketing: true });
    placeOrder(p);
    p.bus.emit("customer.erased", { customerId: "cus_1", email: "ann@example.com", at: p.clock.now().toISOString() });
    expect(m.outbox.list().map((x) => x.template)).toEqual(["account_erased"]);
    expect(m.preferences.get("ann@example.com").marketing).toBe(false);
    p.bus.emit("payment.succeeded", { paymentId: "pay_1", orderId: "o_1", amount: 1, method: "card", at: p.clock.now().toISOString() });
    expect(m.outbox.list()).toHaveLength(1);
  });
});

describe("notification routes", () => {
  test("preferences are per signed-in user", async () => {
    const { call } = setup();
    expect((await call("GET", "/api/account/notifications/preferences")).status).toBe(401);
    expect((await call("GET", "/api/account/notifications/preferences", undefined, ann)).body).toEqual({ orderUpdates: true, marketing: false, sms: false });
    const put = await call("PUT", "/api/account/notifications/preferences", { marketing: true }, ann);
    expect(put.body).toEqual({ orderUpdates: true, marketing: true, sms: false });
    expect((await call("PUT", "/api/account/notifications/preferences", { sms: "yes" }, ann)).status).toBe(400);
  });

  test("staff lists the outbox and triggers processing", async () => {
    const { p, m, call, clock } = setup();
    placeOrder(p, "o_1");
    placeOrder(p, "o_2");
    m.transports.email.failNext(1);
    expect((await call("POST", "/api/admin/notifications/process", undefined, ann)).status).toBe(403);
    expect((await call("POST", "/api/admin/notifications/process", undefined, staff)).body).toEqual({ sent: 1, failed: 1, dead: 0 });
    const failed = await call("GET", "/api/admin/notifications/outbox?status=failed", undefined, staff);
    expect(failed.body).toMatchObject({ total: 1, items: [{ status: "failed", attempts: 1, template: "order_confirmation" }] });
    clock.advance(60_000);
    expect((await call("POST", "/api/admin/notifications/process", undefined, staff)).body.sent).toBe(1);
    const page = await call("GET", "/api/admin/notifications/outbox?limit=1", undefined, staff);
    expect(page.body).toMatchObject({ total: 2, limit: 1, offset: 0 });
    expect((await call("GET", "/api/admin/notifications/outbox?status=bogus", undefined, staff)).status).toBe(400);
  });
});
