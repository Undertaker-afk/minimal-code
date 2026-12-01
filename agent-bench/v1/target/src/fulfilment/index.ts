import type { Cents } from "../money";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { listByCustomer, statsForCustomer, type CustomerOrderStats, type OrderSummary } from "./customer-orders";
import { orderDetails } from "./details";
import { subscribeFulfilmentEvents } from "./event-handlers";
import { OrderRecords } from "./order-records";
import { registerFulfilmentRoutes, type FulfilmentRouteDeps } from "./routes";
import { registerFulfilmentAdminRoutes } from "./routes-admin";
import { Shipments } from "./shipments";
import type { FulfilmentPorts, OrderDetails } from "./types";

export type { CustomerOrderStats, OrderSummary } from "./customer-orders";
export type { OrderRecords } from "./order-records";
export type { Shipments } from "./shipments";
export type * from "./types";

export interface FulfilmentModule {
  records: OrderRecords;
  shipments: Shipments;
  details(orderId: string): OrderDetails | undefined;
  /** What the customer still has to pay; undefined for unknown or cancelled orders. */
  amountDue(orderId: string): Cents | undefined;
  listByCustomer(customerId: string): OrderSummary[];
  statsForCustomer(customerId: string): CustomerOrderStats;
  register(router: Router): void;
}

export function createFulfilmentModule(p: Platform, ports: FulfilmentPorts): FulfilmentModule {
  const records = new OrderRecords(p);
  const shipments = new Shipments(p, records, ports.shipping);
  subscribeFulfilmentEvents(p, records);
  const routeDeps: FulfilmentRouteDeps = { p, ports, records, details: (r) => orderDetails(p, ports, shipments, r) };

  return {
    records,
    shipments,
    details(orderId) {
      const r = records.get(orderId);
      return r && routeDeps.details(r);
    },
    amountDue(orderId) {
      const r = records.get(orderId);
      return r && r.status !== "cancelled" ? r.grandTotal : undefined;
    },
    listByCustomer: (customerId) => listByCustomer(records, customerId),
    statsForCustomer: (customerId) => statsForCustomer(records, customerId),
    register(router) {
      registerFulfilmentRoutes(router, routeDeps);
      registerFulfilmentAdminRoutes(router, routeDeps, shipments);
    },
  };
}
