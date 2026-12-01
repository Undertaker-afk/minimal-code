import type { Cents } from "../money";
import type { CartLine } from "../discounts";

/** Fulfilment facts about a core order, supplied by the fulfilment domain. */
export interface OrderMeta {
  status: string;
  country: string;
  grandTotal: Cents;
  shipping: Cents;
  customerId?: string;
}

export interface RefundRecord {
  orderId: string;
  amount: Cents;
  at: string;
}

export interface ReportingPorts {
  orderMeta: (orderId: string) => OrderMeta | undefined;
  refunds: () => RefundRecord[];
}

/** A core order joined with its fulfilment data and refunds, ready for aggregation. */
export interface ReportOrder {
  id: string;
  createdAt: string;
  status: string;
  country: string;
  lines: CartLine[];
  gross: Cents;
  discounts: Cents;
  shipping: Cents;
  refunds: Cents;
  net: Cents;
}

export interface Totals {
  orders: number;
  units: number;
  gross: Cents;
  discounts: Cents;
  shipping: Cents;
  refunds: Cents;
  net: Cents;
}

export type GroupBy = "day" | "week" | "month" | "category" | "country";
export const GROUP_BY: readonly GroupBy[] = ["day", "week", "month", "category", "country"];
