import type { Cents } from "../money";

/** Event types clients may send. `purchase` is recorded server-side from `order.placed`. */
export const CLIENT_EVENT_TYPES = ["page_view", "product_view", "search", "add_to_cart", "checkout_start"] as const;
export type ClientEventType = (typeof CLIENT_EVENT_TYPES)[number];
export type EventType = ClientEventType | "purchase";

export interface PurchaseLine {
  sku: string;
  qty: number;
  revenue: Cents;
}

export interface AnalyticsEvent {
  eventId: string;
  type: EventType;
  sessionId: string;
  /** ISO timestamp, never in the future relative to ingestion time. */
  at: string;
  customerId?: string;
  email?: string;
  sku?: string;
  query?: string;
  path?: string;
  orderId?: string;
  /** Purchase only: order grand total. */
  revenue?: Cents;
  lines?: PurchaseLine[];
}

/** What `track()` accepts: id and timestamp are optional and filled in by the module. */
export type TrackInput = Omit<AnalyticsEvent, "eventId" | "at"> & { eventId?: string; at?: string };

export const SESSION_GAP_MS = 30 * 60_000;
