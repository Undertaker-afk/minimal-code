import { describe, expect, test } from "bun:test";
import { createApi } from "../../src/web/client/core/api";
import { describeCheckoutError, fetchQuote, quoteFromRates } from "../../src/web/client/services/checkout";
import type { ShippingRate } from "../../src/web/client/types";

const rate = (id: string, price: number): ShippingRate => ({ id, carrier: id.toUpperCase(), service: "Standard", price, minDays: 1, maxDays: 3, earliest: "2026-12-02", latest: "2026-12-04" });
const totals = { subtotal: 2000, discount: 200, total: 1800 };

describe("checkout helpers", () => {
  test("quoteFromRates picks the selected rate, else the cheapest", () => {
    const rates = [rate("dhl", 590), rate("gls", 490)];
    expect(quoteFromRates(totals, rates).rateId).toBe("gls");
    const q = quoteFromRates(totals, rates, "dhl");
    expect([q.rateId, q.shippingPrice, q.grandTotal, q.vat]).toEqual(["dhl", 590, 2390, undefined]);
  });

  test("fetchQuote falls back to shipping rates when the quote endpoint fails", async () => {
    const calls: string[] = [];
    const api = createApi({
      fetch: (async (url: string) => {
        calls.push(url);
        if (url === "/api/checkout/quote") return new Response('{"error":"not found"}', { status: 404 });
        return new Response(JSON.stringify({ rates: [rate("dpd", 450)], weightGrams: 300 }));
      }) as unknown as typeof fetch,
    });
    const q = await fetchQuote(api, { lines: [{ sku: "TEA-001", qty: 1 }], discount: 200, country: "DE", couponCodes: [] }, totals);
    expect(calls).toEqual(["/api/checkout/quote", "/api/shipping/rates"]);
    expect(q.grandTotal).toBe(2250);
  });

  test("describeCheckoutError explains out-of-stock with the product name", () => {
    const msg = describeCheckoutError(new Error("out of stock: TEA-001"), (sku) => (sku === "TEA-001" ? "Green Tea" : undefined));
    expect(msg).toContain("Green Tea is out of stock");
    expect(describeCheckoutError(new Error("cart is empty"))).toBe("Your cart is empty.");
  });
});
