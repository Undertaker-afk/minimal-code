import { expect, test } from "bun:test";
import { customer, setup } from "./helpers";

const at = "2026-01-05T10:00:00.000Z";

test("payment.succeeded marks the order paid; amountDue follows the grand total", async () => {
  const { placed, emit, fulfilment, events } = setup();
  const id = await placed();
  expect(fulfilment.amountDue(id)).toBe(1279);
  expect(fulfilment.amountDue("o_missing")).toBeUndefined();
  emit("payment.succeeded", { paymentId: "pi_1", orderId: id, amount: 1279, method: "card", at });
  expect(fulfilment.records.get(id)!.status).toBe("paid");
  expect(fulfilment.details(id)!.history).toEqual([{ at: "2026-01-05T09:00:00.000Z", from: "pending_payment", to: "paid" }]);
  expect(events.at(-1)).toEqual({ name: "order.status_changed", payload: { orderId: id, from: "pending_payment", to: "paid", at: "2026-01-05T09:00:00.000Z" } });
});

test("only a full refund moves the order to refunded", async () => {
  const { placed, emit, fulfilment } = setup();
  const id = await placed(customer);
  emit("payment.succeeded", { paymentId: "pi_1", orderId: id, amount: 1279, method: "card", at });
  emit("payment.refunded", { paymentId: "pi_1", refundId: "re_1", orderId: id, amount: 279, at });
  expect(fulfilment.records.get(id)!.status).toBe("paid");
  expect(fulfilment.statsForCustomer("cus_7").total).toBe(1000);
  emit("payment.refunded", { paymentId: "pi_1", refundId: "re_2", orderId: id, amount: 1000, at });
  expect(fulfilment.records.get(id)!.status).toBe("refunded");
});

test("customer.erased anonymizes the customer's orders but keeps the country", async () => {
  const { placed, emit, fulfilment, call } = setup();
  const id = await placed(customer);
  emit("customer.erased", { customerId: "cus_7", email: "ada@example.com", at });
  const r = fulfilment.records.get(id)!;
  expect(r).toMatchObject({ customerId: undefined, name: "Erased customer", address: { line1: "", country: "DE" } });
  expect(r.email).not.toContain("ada");
  expect((await call("GET", "/api/account/orders", undefined, customer)).body).toEqual([]);
});
