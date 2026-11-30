import type { Platform } from "../platform/platform";
import type { Shipments } from "./shipments";
import type { FulfilmentPorts, OrderDetails, OrderRecord } from "./types";

/** Joins the core order, the fulfilment record, the payment and the shipment into one view. */
export function orderDetails(p: Platform, ports: FulfilmentPorts, shipments: Shipments, r: OrderRecord): OrderDetails {
  const order = p.deps.orders.get(r.orderId)!;
  const payment = ports.paymentFor(r.orderId);
  const s = shipments.forOrder(r.orderId);
  return {
    order,
    status: r.status,
    email: r.email,
    name: r.name,
    address: r.address,
    shipping: r.shipping,
    tax: r.tax,
    grandTotal: r.grandTotal,
    ...(payment ? { payment } : {}),
    ...(s ? { shipment: { id: s.id, carrier: s.carrier, trackingNumber: s.trackingNumber, status: s.status, events: s.events, estimate: s.estimate } } : {}),
    history: r.history,
  };
}
