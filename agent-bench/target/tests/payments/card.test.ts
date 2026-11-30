import { describe, expect, test } from "bun:test";
import { cardBrand, checkCard, isExpired, luhnValid } from "../../src/payments/card";
import { canTransition, assertTransition } from "../../src/payments/state-machine";
import { Invoice, InvoiceBook } from "../../src/payments/invoice";
import { planRefund } from "../../src/payments/refunds";
import { formatMinor } from "../../src/payments/currency";
import type { PaymentIntent } from "../../src/payments";

describe("card checks", () => {
  test("luhn", () => {
    expect(luhnValid("4242424242424242")).toBe(true);
    expect(luhnValid("4242424242424241")).toBe(false);
    expect(luhnValid("42")).toBe(false);
  });

  test("brand detection", () => {
    expect(cardBrand("4242424242424242")).toBe("visa");
    expect(cardBrand("5555555555554444")).toBe("mastercard");
    expect(cardBrand("378282246310005")).toBe("amex");
    expect(cardBrand("6011111111111117")).toBe("unknown");
  });

  test("expiry runs through the end of the month", () => {
    expect(isExpired(3, 2026, new Date("2026-03-31T23:59:00Z"))).toBe(false);
    expect(isExpired(3, 2026, new Date("2026-04-01T00:00:00Z"))).toBe(true);
    expect(isExpired(12, 30, new Date("2026-04-01T00:00:00Z"))).toBe(false);
  });

  test("checkCard masks and validates cvc", () => {
    const c = checkCard({ number: "4242-4242-4242-4242", expMonth: 1, expYear: 2030, cvc: "123", name: "A" });
    expect(c).toMatchObject({ brand: "visa", last4: "4242", masked: "••••••••••••4242" });
    expect(() => checkCard({ number: "378282246310005", expMonth: 1, expYear: 2030, cvc: "123", name: "A" })).toThrow("cvc");
  });
});

describe("state machine", () => {
  test("allowed and forbidden transitions", () => {
    expect(canTransition("requires_confirmation", "processing")).toBe(true);
    expect(canTransition("succeeded", "partially_refunded")).toBe(true);
    expect(canTransition("failed", "succeeded")).toBe(false);
    expect(() => assertTransition("canceled", "processing")).toThrow("cannot go from canceled to processing");
  });
});

describe("invoices", () => {
  test("yearly gapless numbering and 14-day terms", () => {
    const book = new InvoiceBook();
    const a = book.issue("ord_1", new Date("2026-12-30T12:00:00Z"));
    const b = book.issue("ord_2", new Date("2027-01-02T12:00:00Z"));
    expect(a.number).toBe("INV-2026-000001");
    expect(a.dueDate).toBe("2027-01-13");
    expect(b.number).toBe("INV-2027-000001");
    expect(book.forOrder("ord_1")).toBe(a);
  });

  test("calculateTotal subtracts credit notes", () => {
    const inv = new Invoice("INV-1", "ord_1", new Date("2026-01-01"), "2026-01-15").addItem("Order", 5000).addItem("Shipping", 490);
    expect(inv.calculateTotal()).toBe(5490);
    inv.addCredit("Refund", 1000);
    expect(inv.calculateTotal()).toBe(4490);
    expect(inv.isOverdue(new Date("2026-01-16"))).toBe(true);
    inv.addCredit("Refund", 9999);
    expect(inv.calculateTotal()).toBe(0);
    expect(inv.isOverdue(new Date("2026-01-16"))).toBe(false);
  });
});

describe("refund planning", () => {
  const paid = { id: "pi_1", amount: 1000, refunded: 0, status: "succeeded" } as PaymentIntent;

  test("defaults to the full remaining amount", () => {
    expect(planRefund(paid)).toEqual({ amount: 1000, nextStatus: "refunded" });
    expect(planRefund({ ...paid, refunded: 400, status: "partially_refunded" }, 100)).toEqual({ amount: 100, nextStatus: "partially_refunded" });
  });

  test("rejects over-refunds and unpaid intents", () => {
    expect(() => planRefund(paid, 1001)).toThrow(`refundable amount of ${formatMinor(1000)}`);
    expect(() => planRefund({ ...paid, status: "failed" })).toThrow("cannot be refunded");
    expect(() => planRefund(paid, 0)).toThrow("positive");
  });
});
