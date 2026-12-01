import { expect, test } from "bun:test";
import { assertTransition, canTransition } from "../../src/fulfilment/status-machine";

test("orders move forward through payment, packing and delivery", () => {
  expect(canTransition("pending_payment", "paid")).toBe(true);
  expect(canTransition("paid", "packed")).toBe(true);
  expect(canTransition("shipped", "delivered")).toBe(true);
  expect(canTransition("delivered", "refunded")).toBe(true);
});

test("only unshipped orders can be cancelled and terminal states stay put", () => {
  expect(canTransition("paid", "cancelled")).toBe(true);
  expect(canTransition("shipped", "cancelled")).toBe(false);
  expect(canTransition("refunded", "paid")).toBe(false);
  expect(() => assertTransition("pending_payment", "shipped")).toThrow("cannot go from pending_payment to shipped");
});
