import { describe, expect, test } from "bun:test";
import { customer, setup, today } from "./helpers";

describe("sales report", () => {
  test("requires staff", async () => {
    const { call } = await setup();
    expect((await call("/api/admin/reports/sales", null)).status).toBe(401);
    expect((await call("/api/admin/reports/sales", customer)).status).toBe(403);
  });

  test("joins fulfilment meta and refunds; unregistered orders fall back to core totals", async () => {
    const { call, order, meta, refunds } = await setup();
    const a = await order([["TEA-1", 2]]);
    await order([["KET-1", 1]]);
    meta.set(a.id, { status: "paid", country: "AT", grandTotal: 2490, shipping: 490 });
    refunds.push({ orderId: a.id, amount: 500, at: new Date().toISOString() });
    const res = await call(`/api/admin/reports/sales?from=${today()}&to=${today()}&groupBy=country`);
    expect(res.status).toBe(200);
    const body = (await res.json()) as any;
    expect(body.rows).toEqual([
      { key: "unknown", orders: 1, units: 1, gross: 3000, discounts: 0, shipping: 0, refunds: 0, net: 3000 },
      { key: "AT", orders: 1, units: 2, gross: 2000, discounts: 0, shipping: 490, refunds: 500, net: 1990 },
    ]);
    expect(body.totals).toEqual({ orders: 2, units: 3, gross: 5000, discounts: 0, shipping: 490, refunds: 500, net: 4990 });
    expect(body.display.net).toBe("49,90 €");
  });

  test("cancelled orders are excluded", async () => {
    const { reporting, order, meta } = await setup();
    const a = await order([["TEA-1", 1]]);
    meta.set(a.id, { status: "cancelled", country: "DE", grandTotal: 1490, shipping: 490 });
    expect(reporting.salesReport({ from: today(), to: today() }, "day").totals.orders).toBe(0);
  });

  test("category grouping splits an order and counts it in each category", async () => {
    const { reporting, order, meta } = await setup();
    const a = await order([["TEA-1", 1], ["KET-1", 1]]);
    meta.set(a.id, { status: "paid", country: "DE", grandTotal: 4490, shipping: 490 });
    const r = reporting.salesReport({ from: today(), to: today() }, "category");
    expect(r.rows.map((x) => [x.key, x.orders, x.gross, x.shipping, x.net])).toEqual([
      ["kitchen", 1, 3000, 367, 3367],
      ["tea", 1, 1000, 123, 1123],
    ]);
    expect(r.totals.orders).toBe(1);
  });

  test("time grouping fills empty days", async () => {
    const { reporting, order } = await setup();
    await order([["TEA-1", 1]]);
    const end = new Date(`${today()}T00:00:00Z`);
    const from = new Date(end.getTime() - 2 * 86_400_000).toISOString().slice(0, 10);
    const r = reporting.salesReport({ from, to: today() }, "day");
    expect(r.rows.map((x) => x.orders)).toEqual([0, 0, 1]);
  });

  test("csv format downloads a file", async () => {
    const { call, order } = await setup();
    await order([["TEA-1", 3]]);
    const res = await call(`/api/admin/reports/sales?preset=last7&groupBy=month&format=csv`);
    expect(res.headers.get("content-type")).toContain("text/csv");
    expect(res.headers.get("content-disposition")).toContain("sales-");
    const lines = (await res.text()).trim().split("\r\n");
    expect(lines.at(-1)).toBe("TOTAL,1,3,30.00,0.00,0.00,0.00,30.00");
  });

  test("validates groupBy, format and locale", async () => {
    const { call } = await setup();
    expect((await call("/api/admin/reports/sales?groupBy=year")).status).toBe(400);
    expect((await call("/api/admin/reports/sales?format=xml")).status).toBe(400);
    expect((await call("/api/admin/reports/sales?preset=ytd&from=2026-01-01")).status).toBe(400);
    expect((await call("/api/admin/reports/sales?locale=not_a_locale!")).status).toBe(400);
    const en = (await (await call("/api/admin/reports/sales?locale=en-US")).json()) as any;
    expect(en.display.net).toBe("€0.00");
  });
});
