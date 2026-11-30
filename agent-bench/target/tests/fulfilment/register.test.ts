import { expect, test } from "bun:test";
import { address, customer, setup } from "./helpers";

test("registers a core order with shipping, tax and grand total", async () => {
  const { call, coreOrder, events } = setup();
  const order = await coreOrder();
  const res = await call("POST", `/api/orders/${order.id}/fulfilment`, { email: "Ada@Example.com", name: "Ada", address, shippingRateId: "dhl-standard" });
  expect(res.status).toBe(201);
  expect(res.body).toMatchObject({
    status: "pending_payment",
    email: "ada@example.com",
    address: { country: "DE" },
    shipping: { rateId: "dhl-standard", carrier: "DHL", price: 499, free: false },
    tax: { gross: 780 },
    grandTotal: 780 + 499,
  });
  expect(res.body.order.id).toBe(order.id);
  expect(events).toContainEqual({
    name: "order.placed",
    payload: expect.objectContaining({ orderId: order.id, goodsTotal: 780, shipping: 499, grandTotal: 1279, country: "DE", couponCodes: [] }),
  });
});

test("free shipping from the promotions port zeroes the shipping price", async () => {
  const { call, placed } = setup();
  const id = await placed(undefined, { couponCodes: ["FREESHIP"] });
  const { body } = await call("GET", `/api/orders/${id}/details`);
  expect(body.shipping).toMatchObject({ price: 0, free: true });
  expect(body.grandTotal).toBe(780);
});

test("rejects unknown orders, duplicates, bad bodies and unavailable rates", async () => {
  const { call, coreOrder, placed } = setup();
  const body = { email: "a@b.de", name: "A", address, shippingRateId: "dhl-standard" };
  expect((await call("POST", "/api/orders/nope/fulfilment", body)).status).toBe(404);
  const id = await placed();
  expect((await call("POST", `/api/orders/${id}/fulfilment`, body)).status).toBe(409);
  const order = await coreOrder();
  const invalid = await call("POST", `/api/orders/${order.id}/fulfilment`, { ...body, email: "nope" });
  expect(invalid.status).toBe(400);
  expect(invalid.body.issues).toContainEqual({ path: "email", message: "has an invalid format" });
  const gls = await call("POST", `/api/orders/${order.id}/fulfilment`, { ...body, address: { ...address, country: "CH" }, shippingRateId: "gls-business" });
  expect(gls.status).toBe(422);
});

test("links signed-in customers and lists their orders", async () => {
  const { call, placed, fulfilment } = setup();
  const first = await placed(customer);
  const second = await placed(customer);
  await placed();
  const res = await call("GET", "/api/account/orders", undefined, customer);
  expect(res.body.map((o: { id: string }) => o.id)).toEqual([second, first]);
  expect(res.body[0]).toMatchObject({ status: "pending_payment", grandTotal: 1279, itemCount: 2 });
  expect(fulfilment.statsForCustomer("cus_7")).toMatchObject({ count: 2, total: 2558 });
  expect(fulfilment.statsForCustomer("cus_unknown")).toEqual({ count: 0, total: 0 });
  expect((await call("GET", "/api/account/orders")).status).toBe(401);
});

test("details include the payment from the payments port", async () => {
  const { call, placed, payments } = setup();
  const id = await placed();
  payments.set(id, { id: "pi_1", status: "succeeded", method: "card", amount: 1279, refunded: 0 });
  const { body } = await call("GET", `/api/orders/${id}/details`);
  expect(body.payment).toEqual({ id: "pi_1", status: "succeeded", method: "card", amount: 1279, refunded: 0 });
  expect((await call("GET", "/api/orders/o999999/details")).status).toBe(404);
});
