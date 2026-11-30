import type { Order } from "../orders";
import { inRange } from "../util/dates";
import { toDateRange, type ReportRange } from "./date-range";
import type { ReportingPorts, ReportOrder } from "./types";

/** Statuses that never turned into revenue. */
const EXCLUDED = new Set(["cancelled"]);

function toReportOrder(order: Order, ports: ReportingPorts, refunded: number): ReportOrder {
  // Orders checked out without fulfilment info have no shipping or address.
  const meta = ports.orderMeta(order.id) ?? { status: "unregistered", country: "unknown", grandTotal: order.totals.total, shipping: 0 };
  return {
    id: order.id,
    createdAt: order.createdAt,
    status: meta.status,
    country: meta.country,
    lines: order.lines,
    gross: order.totals.subtotal,
    discounts: order.totals.discount,
    shipping: meta.shipping,
    refunds: refunded,
    net: meta.grandTotal - refunded,
  };
}

/** Orders placed within the range; refunds are attributed to their order regardless of refund date. */
export function collectOrders(orders: readonly Order[], ports: ReportingPorts, range: ReportRange): ReportOrder[] {
  const span = toDateRange(range);
  const refunded = new Map<string, number>();
  for (const r of ports.refunds()) refunded.set(r.orderId, (refunded.get(r.orderId) ?? 0) + r.amount);
  return orders
    .filter((o) => inRange(new Date(o.createdAt), span))
    .map((o) => toReportOrder(o, ports, refunded.get(o.id) ?? 0))
    .filter((o) => !EXCLUDED.has(o.status))
    .sort((a, b) => a.createdAt.localeCompare(b.createdAt));
}
