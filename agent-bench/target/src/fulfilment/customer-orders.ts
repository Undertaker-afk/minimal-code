import type { Cents } from "../money";
import type { OrderRecords } from "./order-records";
import type { OrderRecord, OrderStatus } from "./types";

export interface OrderSummary {
  id: string;
  createdAt: string;
  status: OrderStatus;
  grandTotal: Cents;
  itemCount: number;
}

export interface CustomerOrderStats {
  count: number;
  /** Amount actually kept: grand totals minus refunds, cancelled orders excluded. */
  total: Cents;
  lastOrderAt?: string;
}

export const summarize = (r: OrderRecord): OrderSummary => ({
  id: r.orderId,
  createdAt: r.registeredAt,
  status: r.status,
  grandTotal: r.grandTotal,
  itemCount: r.itemCount,
});

export function listByCustomer(records: OrderRecords, customerId: string): OrderSummary[] {
  return records.forCustomer(customerId).map(summarize);
}

export function statsForCustomer(records: OrderRecords, customerId: string): CustomerOrderStats {
  const orders = records.forCustomer(customerId).filter((r) => r.status !== "cancelled");
  return {
    count: orders.length,
    total: orders.reduce((sum, r) => sum + r.grandTotal - r.refunded, 0),
    ...(orders.length ? { lastOrderAt: orders[0].registeredAt } : {}),
  };
}
