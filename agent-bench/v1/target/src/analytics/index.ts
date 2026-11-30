import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { ShopEvents } from "../platform/events";
import { IdSequence } from "../util/ids";
import { EventStore } from "./event-store";
import { clampTimestamp } from "./ingest";
import { registerAnalyticsRoutes } from "./routes";
import { activeSessionId } from "./sessions";
import type { TrackInput } from "./types";

export type { AnalyticsEvent, EventType, TrackInput } from "./types";
export { EventStore } from "./event-store";

export interface AnalyticsModule {
  events: EventStore;
  /** Records a server-side event. Returns false for a duplicate `eventId`. */
  track(event: TrackInput): boolean;
  register(router: Router): void;
}

export function createAnalyticsModule(p: Platform): AnalyticsModule {
  const events = new EventStore();
  const ids = new IdSequence("evs");

  const track = (input: TrackInput): boolean => {
    const { eventId, at, ...rest } = input;
    return events.append({ ...rest, eventId: eventId ?? ids.take(), at: clampTimestamp(at, p.clock.now()) });
  };

  const recordPurchase = (o: ShopEvents["order.placed"]) => {
    const at = new Date(o.at);
    const sessionId = (o.customerId && activeSessionId(events.query({ customerId: o.customerId }), o.customerId, at)) || `order:${o.orderId}`;
    track({
      eventId: `purchase:${o.orderId}`,
      type: "purchase",
      sessionId,
      at: o.at,
      orderId: o.orderId,
      customerId: o.customerId,
      email: o.email,
      revenue: o.grandTotal,
      lines: o.lines.map((l) => ({ sku: l.sku, qty: l.qty, revenue: l.unitPrice * l.qty })),
    });
  };

  p.bus.on("order.placed", recordPurchase);
  p.bus.on("customer.erased", (e) => void events.eraseCustomer(e.customerId, e.email));

  return { events, track, register: (router) => registerAnalyticsRoutes(router, p, events) };
}
