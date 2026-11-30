import { describe, expect, test } from "bun:test";
import { bucketKey, bucketize } from "../../src/analytics/buckets";
import { weeklyCohorts } from "../../src/analytics/cohorts";
import { EventStore } from "../../src/analytics/event-store";
import { funnel } from "../../src/analytics/funnel";
import { ingestBatch } from "../../src/analytics/ingest";
import { buildSessions } from "../../src/analytics/sessions";
import type { AnalyticsEvent } from "../../src/analytics/types";
import { placed, setup } from "./helpers";

const ev = (type: AnalyticsEvent["type"], at: string, sessionId = "s1", extra: Partial<AnalyticsEvent> = {}): AnalyticsEvent => ({
  eventId: `${sessionId}-${type}-${at}`,
  type,
  sessionId,
  at,
  ...extra,
});

describe("ingest", () => {
  const now = new Date("2026-01-07T12:00:00Z");
  let n = 0;
  const ctx = { now, newId: () => `e${++n}` };

  test("accepts valid events and rejects invalid ones individually", () => {
    const store = new EventStore();
    const r = ingestBatch(store, { events: [{ type: "page_view", sessionId: "s1" }, { type: "purchase", sessionId: "s1" }, { type: "search" }] }, ctx);
    expect(r).toMatchObject({ accepted: 1, rejected: 2, duplicates: 0 });
    expect(r.issues.map((i) => i.path)).toEqual(["events[1].type", "events[2].sessionId"]);
    expect(store.size).toBe(1);
  });

  test("deduplicates by eventId across batches", () => {
    const store = new EventStore();
    const batch = { events: [{ eventId: "x1", type: "page_view", sessionId: "s1" }] };
    ingestBatch(store, batch, ctx);
    expect(ingestBatch(store, batch, ctx)).toMatchObject({ accepted: 0, duplicates: 1 });
    expect(store.size).toBe(1);
  });

  test("clamps future timestamps to now and keeps past ones", () => {
    const store = new EventStore();
    ingestBatch(store, { events: [
      { eventId: "f", type: "page_view", sessionId: "s", at: "2030-01-01T00:00:00Z" },
      { eventId: "p", type: "page_view", sessionId: "s", at: "2026-01-06T00:00:00Z" },
    ] }, ctx);
    expect(store.query().map((e) => e.at)).toEqual(["2026-01-06T00:00:00.000Z", now.toISOString()]);
  });

  test("rejects batches over 50 events or without events", () => {
    const store = new EventStore();
    const many = Array.from({ length: 51 }, () => ({ type: "page_view", sessionId: "s" }));
    expect(() => ingestBatch(store, { events: many }, ctx)).toThrow(/at most 50/);
    expect(() => ingestBatch(store, {}, ctx)).toThrow(/invalid batch/);
  });
});

describe("buckets", () => {
  test("keys for hour/day/week/month", () => {
    const d = new Date("2026-01-08T13:45:00Z"); // Thursday
    expect(bucketKey(d, "hour")).toBe("2026-01-08T13");
    expect(bucketKey(d, "day")).toBe("2026-01-08");
    expect(bucketKey(d, "week")).toBe("2026-01-05");
    expect(bucketKey(d, "month")).toBe("2026-01");
  });

  test("fills empty buckets across the range", () => {
    const range = { from: new Date("2026-01-01T00:00:00Z"), to: new Date("2026-01-04T00:00:00Z") };
    const items = [{ at: new Date("2026-01-03T10:00:00Z") }, { at: new Date("2026-01-03T11:00:00Z") }, { at: new Date("2026-02-01T00:00:00Z") }];
    const rows = bucketize(items, (i) => i.at, range, "day", () => ({ n: 0 }), (a) => a.n++);
    expect(rows).toEqual([
      { key: "2026-01-01", value: { n: 0 } },
      { key: "2026-01-02", value: { n: 0 } },
      { key: "2026-01-03", value: { n: 2 } },
    ]);
  });
});

describe("sessions and funnel", () => {
  test("splits a session after 30 minutes of inactivity", () => {
    const sessions = buildSessions([ev("page_view", "2026-01-07T10:00:00Z"), ev("page_view", "2026-01-07T10:20:00Z"), ev("page_view", "2026-01-07T11:00:00Z")]);
    expect(sessions.map((s) => [s.id, s.events.length])).toEqual([["s1", 2], ["s1#2", 1]]);
  });

  test("counts only steps reached in order", () => {
    const sessions = buildSessions([
      ev("page_view", "2026-01-07T10:00:00Z", "a"),
      ev("product_view", "2026-01-07T10:01:00Z", "a"),
      ev("add_to_cart", "2026-01-07T10:02:00Z", "a"),
      // b adds to cart before viewing a product: stops at product_view
      ev("page_view", "2026-01-07T10:00:00Z", "b"),
      ev("add_to_cart", "2026-01-07T10:01:00Z", "b"),
      ev("product_view", "2026-01-07T10:02:00Z", "b"),
      ev("search", "2026-01-07T10:00:00Z", "c"),
    ]);
    const f = funnel(sessions, ["page_view", "product_view", "add_to_cart"]);
    expect(f).toEqual([
      { step: "page_view", sessions: 2, rate: 1 },
      { step: "product_view", sessions: 2, rate: 1 },
      { step: "add_to_cart", sessions: 1, rate: 0.5 },
    ]);
  });
});

describe("cohorts", () => {
  test("weekly retention by first purchase", () => {
    const buy = (who: string, at: string) => ev("purchase", at, `o-${who}-${at}`, { customerId: who });
    const cohorts = weeklyCohorts(
      [buy("a", "2026-01-05T10:00:00Z"), buy("b", "2026-01-06T10:00:00Z"), buy("a", "2026-01-13T10:00:00Z"), buy("c", "2026-01-14T10:00:00Z")],
      2,
      new Date("2026-01-15T00:00:00Z"),
    );
    expect(cohorts).toEqual([
      { cohort: "2026-01-05", size: 2, retention: [1, 0.5] },
      { cohort: "2026-01-12", size: 1, retention: [1] },
    ]);
  });
});

describe("module", () => {
  test("records purchases from order.placed into the customer's active session", () => {
    const { p, analytics } = setup();
    analytics.track({ type: "checkout_start", sessionId: "web-1", customerId: "cus_1", at: "2026-01-07T11:50:00Z" });
    p.bus.emit("order.placed", placed({ customerId: "cus_1" }));
    p.bus.emit("order.placed", placed({ orderId: "o2" }));
    const purchases = analytics.events.query({ type: "purchase" });
    expect(purchases.map((e) => [e.orderId, e.sessionId, e.revenue])).toEqual([["o1", "web-1", 2290], ["o2", "order:o2", 2290]]);
    expect(purchases[0].lines).toEqual([{ sku: "TEA-1", qty: 2, revenue: 1800 }]);
  });

  test("a re-emitted order.placed is not counted twice", () => {
    const { p, analytics } = setup();
    p.bus.emit("order.placed", placed());
    p.bus.emit("order.placed", placed());
    expect(analytics.events.query({ type: "purchase" })).toHaveLength(1);
  });

  test("customer.erased strips the customer id and email", () => {
    const { p, analytics } = setup();
    p.bus.emit("order.placed", placed({ customerId: "cus_9", email: "gone@x.test" }));
    p.bus.emit("customer.erased", { customerId: "cus_9", email: "gone@x.test", at: "2026-01-08T00:00:00Z" });
    const [e] = analytics.events.query();
    expect(e.customerId).toBeUndefined();
    expect(e.email).toBeUndefined();
    expect(e.revenue).toBe(2290);
  });
});
