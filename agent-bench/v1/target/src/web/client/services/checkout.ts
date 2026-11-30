import { ApiError, type ApiClient } from "../core/api";
import type { Order, PaymentIntent, ShippingRate, TaxBreakdown, Totals } from "../types";
import type { CartLineState, CartSync } from "./cart-sync";

export interface QuoteView {
  subtotal: number;
  discount: number;
  shippingPrice: number;
  freeShipping: boolean;
  /** VAT included in the total; unknown when only shipping rates were available. */
  vat?: number;
  grandTotal: number;
  rates: ShippingRate[];
  rateId?: string;
}

export interface QuoteInput {
  lines: CartLineState[];
  discount: number;
  country: string;
  shippingRateId?: string;
  couponCodes: string[];
}

interface QuoteResponse {
  subtotal: number;
  discount: number;
  shipping: ShippingRate | null;
  shippingPrice: number;
  freeShipping: boolean;
  tax: TaxBreakdown;
  grandTotal: number;
  rates: ShippingRate[];
}

/** Client-side estimate used when `/api/checkout/quote` is unavailable. Picks the selected or cheapest rate. */
export function quoteFromRates(totals: Totals, rates: ShippingRate[], selectedId?: string): QuoteView {
  const rate = rates.find((r) => r.id === selectedId) ?? [...rates].sort((a, b) => a.price - b.price)[0];
  const shippingPrice = rate?.price ?? 0;
  return {
    subtotal: totals.subtotal,
    discount: totals.discount,
    shippingPrice,
    freeShipping: false,
    grandTotal: totals.total + shippingPrice,
    rates,
    rateId: rate?.id,
  };
}

export async function fetchQuote(api: ApiClient, input: QuoteInput, totals: Totals): Promise<QuoteView> {
  try {
    const q = await api.post<QuoteResponse>("/api/checkout/quote", input);
    return {
      subtotal: q.subtotal,
      discount: q.discount,
      shippingPrice: q.shippingPrice,
      freeShipping: q.freeShipping,
      vat: q.tax?.vat,
      grandTotal: q.grandTotal,
      rates: q.rates,
      rateId: q.shipping?.id,
    };
  } catch {
    const { rates } = await api.post<{ rates: ShippingRate[] }>("/api/shipping/rates", { country: input.country, lines: input.lines });
    return quoteFromRates(totals, rates, input.shippingRateId);
  }
}

/** Turns core checkout failures ("out of stock: TEA-001") into something a shopper can act on. */
export function describeCheckoutError(err: unknown, nameOf: (sku: string) => string | undefined = () => undefined): string {
  const message = err instanceof Error ? err.message : String(err);
  const stock = /out of stock:?\s*([\w-]+)/i.exec(message);
  if (stock) {
    const name = nameOf(stock[1]) ?? stock[1];
    return `Sorry, ${name} is out of stock in the quantity you chose. Lower the quantity or remove it, then try again.`;
  }
  if (/cart is empty/i.test(message)) return "Your cart is empty.";
  return message || "We could not place your order. Please try again.";
}

export interface Contact {
  email: string;
  name: string;
  address: { line1: string; line2?: string; city: string; postalCode: string; country: string };
  shippingRateId: string;
}

export interface PlacedOrder {
  order: Order;
  /** Set when the order exists but fulfilment details could not be registered. */
  fulfilmentError?: string;
}

/** Converts the cart into an order and registers shipping details. Clears the local cart on success. */
export async function placeOrder(api: ApiClient, cart: CartSync, contact: Contact): Promise<PlacedOrder> {
  const server = await cart.load();
  if (!server || !server.items.length) throw new ApiError(400, "Your cart is empty.");
  const couponCodes = cart.couponCodes();
  const order = await api.post<Order>(`/carts/${server.id}/checkout`);
  cart.clear();
  try {
    await api.post(`/api/orders/${encodeURIComponent(order.id)}/fulfilment`, { ...contact, couponCodes });
    return { order };
  } catch (err) {
    return { order, fulfilmentError: err instanceof Error ? err.message : String(err) };
  }
}

export type PaymentInput =
  | { method: "card"; card: { number: string; expMonth: number; expYear: number; cvc: string; name: string } }
  | { method: "invoice" };

/** Creates and confirms a payment intent. A declined card resolves with `status: "failed"`. */
export async function payOrder(api: ApiClient, orderId: string, payment: PaymentInput): Promise<PaymentIntent> {
  const intent = await api.post<PaymentIntent>("/api/payments/intents", { orderId, method: payment.method });
  return api.post<PaymentIntent>(`/api/payments/intents/${encodeURIComponent(intent.id)}/confirm`, payment.method === "card" ? { card: payment.card } : {});
}
