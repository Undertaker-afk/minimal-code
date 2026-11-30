import { expect, test } from "bun:test";
import { customer, setup, staff } from "./helpers";

const at = "2026-01-05T10:00:00.000Z";

async function paidOrder() {
  const ctx = setup();
  const id = await ctx.placed();
  ctx.emit("payment.succeeded", { paymentId: "pi_1", orderId: id, amount: 1279, method: "card", at });
  return { ...ctx, id };
}

test("staff list orders filtered by status and search, customers are forbidden", async () => {
  const { call, placed, emit } = setup();
  const a = await placed();
  const b = await placed(customer);
  emit("payment.succeeded", { paymentId: "pi_1", orderId: b, amount: 1279, method: "card", at });
  expect((await call("GET", "/api/admin/orders", undefined, customer)).status).toBe(403);
  const all = await call("GET", "/api/admin/orders?limit=1", undefined, staff);
  expect(all.body).toMatchObject({ total: 2, limit: 1, offset: 0, items: [{ id: b, status: "paid", country: "DE", itemCount: 2 }] });
  const pending = await call("GET", "/api/admin/orders?status=pending_payment&q=ADA", undefined, staff);
  expect(pending.body.items.map((r: { id: string }) => r.id)).toEqual([a]);
  expect((await call("GET", "/api/admin/orders?status=lost", undefined, staff)).status).toBe(400);
});

test("ships a paid order and follows tracking events to delivery", async () => {
  const { call, id, events } = await paidOrder();
  const created = await call("POST", `/api/admin/orders/${id}/shipments`, {}, staff);
  expect(created.status).toBe(201);
  expect(created.body).toMatchObject({ carrier: "DHL", status: "label_created", estimate: { earliest: "2026-01-06", latest: "2026-01-07" } });
  expect(created.body.trackingNumber).toMatch(/^\d{12}$/);
  expect((await call("POST", `/api/admin/orders/${id}/shipments`, {}, staff)).status).toBe(409);

  const sid = created.body.id;
  await call("POST", `/api/admin/shipments/${sid}/events`, { status: "picked_up", location: "Berlin" }, staff);
  let details = (await call("GET", `/api/orders/${id}/details`)).body;
  expect(details.status).toBe("shipped");
  const delivered = await call("POST", `/api/admin/shipments/${sid}/events`, { status: "delivered" }, staff);
  expect(delivered.body.events.map((e: { status: string }) => e.status)).toEqual(["label_created", "picked_up", "delivered"]);
  details = (await call("GET", `/api/orders/${id}/details`)).body;
  expect(details.status).toBe("delivered");
  expect(details.shipment).toMatchObject({ id: sid, status: "delivered" });
  expect(details.history.map((h: { to: string }) => h.to)).toEqual(["paid", "packed", "shipped", "delivered"]);
  expect(events.filter((e) => e.name.startsWith("shipment.")).map((e) => e.name)).toEqual(["shipment.created", "shipment.updated", "shipment.updated"]);
  expect((await call("POST", `/api/admin/shipments/${sid}/events`, { status: "in_transit" }, staff)).status).toBe(409);
});

test("carrier override and shipping guards", async () => {
  const { call, id, placed } = await paidOrder();
  const ups = await call("POST", `/api/admin/orders/${id}/shipments`, { carrier: "UPS" }, staff);
  expect(ups.body.trackingNumber).toStartWith("1Z");
  const unpaid = await placed();
  expect((await call("POST", `/api/admin/orders/${unpaid}/shipments`, {}, staff)).status).toBe(409);
  expect((await call("POST", `/api/admin/orders/${unpaid}/shipments`, { carrier: "FedEx" }, staff)).status).toBe(400);
  expect((await call("POST", "/api/admin/shipments/shp_99/events", { status: "delivered" }, staff)).status).toBe(404);
});

test("staff change status along legal transitions only", async () => {
  const { call, id, fulfilment } = await paidOrder();
  const cancelled = await call("POST", `/api/admin/orders/${id}/status`, { status: "cancelled" }, staff);
  expect(cancelled.body.status).toBe("cancelled");
  expect(fulfilment.amountDue(id)).toBeUndefined();
  expect((await call("POST", `/api/admin/orders/${id}/status`, { status: "paid" }, staff)).status).toBe(409);
  expect((await call("POST", `/api/admin/orders/${id}/status`, { status: "lost" }, staff)).status).toBe(400);
  expect((await call("POST", `/api/admin/orders/${id}/status`, { status: "paid" })).status).toBe(401);
});
