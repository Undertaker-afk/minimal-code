import { nowIso, type Platform } from "../platform/platform";
import { DomainError } from "../util/result";
import { array, email, object, optional, string, validate, withDefault } from "../util/schema";
import type { OrderRecords } from "./order-records";
import type { FulfilmentPorts, OrderLine, OrderRecord } from "./types";

export const registrationSchema = object({
  email: email(),
  name: string({ min: 1, max: 120 }),
  address: object({
    line1: string({ min: 1, max: 120 }),
    line2: optional(string({ max: 120 })),
    city: string({ min: 1, max: 80 }),
    postalCode: string({ min: 1, max: 16 }),
    country: string({ pattern: /^[A-Za-z]{2}$/ }),
  }),
  shippingRateId: string({ min: 1, max: 40 }),
  couponCodes: withDefault(array(string({ min: 1, max: 40 }), { max: 10 }), []),
});

/**
 * Attaches customer, address and shipping choice to a core order. Prices the chosen rate
 * (or zero when a promotion grants free shipping), asks the tax domain for the VAT
 * breakdown and publishes `order.placed`.
 */
export function registerOrder(
  p: Platform,
  ports: FulfilmentPorts,
  records: OrderRecords,
  orderId: string,
  input: unknown,
  customerId?: string,
): OrderRecord {
  const order = p.deps.orders.get(orderId);
  if (!order) throw DomainError.notFound("order", orderId);
  if (records.get(orderId)) throw DomainError.conflict(`order ${orderId} is already registered`);
  const body = validate(registrationSchema, input, "fulfilment request");
  const country = body.address.country.toUpperCase();
  const lines: OrderLine[] = order.lines.map(({ sku, category, unitPrice, qty }) => ({ sku, category, unitPrice, qty }));

  const rate = ports.shipping.rate(body.shippingRateId, { country, lines });
  if (!rate) throw new DomainError("unprocessable", `shipping rate ${body.shippingRateId} is not available for ${country}`);
  const goodsTotal = order.totals.total;
  const free = ports.isFreeShipping({ lines, goodsTotal, country, couponCodes: body.couponCodes });
  const shippingPrice = free ? 0 : rate.price;

  const record: OrderRecord = {
    orderId,
    customerId,
    email: body.email.toLowerCase(),
    name: body.name,
    address: { ...body.address, country },
    shipping: { rateId: rate.id, carrier: rate.carrier, service: rate.service, price: shippingPrice, free },
    tax: ports.taxBreakdown(lines, country, order.totals.discount),
    couponCodes: body.couponCodes,
    goodsTotal,
    grandTotal: goodsTotal + shippingPrice,
    itemCount: lines.reduce((n, l) => n + l.qty, 0),
    status: "pending_payment",
    refunded: 0,
    history: [],
    registeredAt: nowIso(p),
  };
  records.add(record);
  p.bus.emit("order.placed", {
    orderId,
    customerId,
    email: record.email,
    name: record.name,
    country,
    lines,
    goodsTotal,
    shipping: shippingPrice,
    grandTotal: record.grandTotal,
    couponCodes: record.couponCodes,
    at: record.registeredAt,
  });
  return record;
}
