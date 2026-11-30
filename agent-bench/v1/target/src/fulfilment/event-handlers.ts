import type { Platform } from "../platform/platform";
import type { OrderRecords } from "./order-records";
import { canTransition } from "./status-machine";

/** Reacts to facts from payments and customers. Returns an unsubscribe function. */
export function subscribeFulfilmentEvents(p: Platform, records: OrderRecords): () => void {
  const offs = [
    p.bus.on("payment.succeeded", (e) => {
      const r = records.get(e.orderId);
      if (r?.status === "pending_payment") records.transition(e.orderId, "paid");
    }),
    p.bus.on("payment.refunded", (e) => {
      const r = records.get(e.orderId);
      if (!r) return;
      r.refunded += e.amount;
      if (r.refunded >= r.grandTotal && canTransition(r.status, "refunded")) records.transition(e.orderId, "refunded");
    }),
    p.bus.on("customer.erased", (e) => {
      records.anonymize(e.customerId, e.email);
    }),
  ];
  return () => offs.forEach((off) => off());
}
