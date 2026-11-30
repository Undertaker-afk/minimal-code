import { Cart } from "../../src/cart";
import { createFulfilmentModule, type FulfilmentPorts, type PaymentSummary } from "../../src/fulfilment";
import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import type { ShopEvents } from "../../src/platform/events";
import { createShippingModule } from "../../src/shipping";
import { caller, seededPlatform } from "../shipping/helpers";

export const staff: Principal = { userId: "usr_1", email: "staff@shop.test", role: "staff", sessionId: "s1" };
export const customer: Principal = { userId: "usr_2", email: "ada@example.com", role: "customer", customerId: "cus_7", sessionId: "s2" };

export const address = { line1: "Hauptstr. 1", city: "Berlin", postalCode: "10115", country: "de" };

/** Fulfilment wired to the real shipping module and simple fake tax/promotion/payment ports. */
export function setup() {
  const p = seededPlatform();
  const payments = new Map<string, PaymentSummary>();
  const ports: FulfilmentPorts = {
    shipping: createShippingModule(p),
    taxBreakdown: (lines, _country, discount) => {
      const gross = lines.reduce((a, l) => a + l.unitPrice * l.qty, 0) - discount;
      const net = Math.round(gross / 1.19);
      return { net, vat: gross - net, gross, lines: [{ rate: 0.19, net, vat: gross - net, gross }], reverseCharge: false };
    },
    isFreeShipping: ({ couponCodes, goodsTotal }) => couponCodes.includes("FREESHIP") || goodsTotal >= 10_000,
    paymentFor: (orderId) => payments.get(orderId),
  };
  const fulfilment = createFulfilmentModule(p, ports);
  const router = new Router();
  fulfilment.register(router);
  const events: { name: string; payload: unknown }[] = [];
  for (const name of ["order.placed", "order.status_changed", "shipment.created", "shipment.updated"] as const) {
    p.bus.on(name, (payload) => void events.push({ name, payload }));
  }

  async function coreOrder(lines: [string, number][] = [["TEA-002", 2]]) {
    const cart = new Cart(p.deps.catalog);
    for (const [sku, qty] of lines) cart.addItem(sku, qty);
    return p.deps.orders.checkout(cart);
  }

  const call = caller(router, p);
  async function placed(principal?: Principal, extra: Record<string, unknown> = {}) {
    const order = await coreOrder();
    const res = await call("POST", `/api/orders/${order.id}/fulfilment`, { email: "Ada@Example.com", name: "Ada", address, shippingRateId: "dhl-standard", ...extra }, principal);
    if (res.status !== 201) throw new Error(JSON.stringify(res.body));
    return order.id;
  }

  const emit = <K extends keyof ShopEvents & string>(name: K, payload: ShopEvents[K]) => p.bus.emit(name, payload);
  return { p, fulfilment, call, coreOrder, placed, payments, events, emit };
}
