import { DomainError } from "../util/result";

export type TrackingStatus = "label_created" | "picked_up" | "in_transit" | "out_for_delivery" | "delivered" | "exception" | "returned";

export interface TrackingEvent {
  at: string;
  status: TrackingStatus;
  location?: string;
  description: string;
}

/** The normal journey of a parcel; events may skip steps but never go back. */
const JOURNEY: readonly TrackingStatus[] = ["label_created", "picked_up", "in_transit", "out_for_delivery", "delivered"];
const TERMINAL: ReadonlySet<TrackingStatus> = new Set(["delivered", "returned"]);

const DESCRIPTIONS: Record<TrackingStatus, string> = {
  label_created: "Shipping label created, parcel awaits pickup",
  picked_up: "Parcel picked up by the carrier",
  in_transit: "Parcel is on its way",
  out_for_delivery: "Parcel is out for delivery",
  delivered: "Parcel delivered",
  exception: "Delivery problem, the carrier will retry",
  returned: "Parcel returned to sender",
};

export const TRACKING_STATUSES = Object.keys(DESCRIPTIONS) as TrackingStatus[];

export function canAdvance(from: TrackingStatus, to: TrackingStatus): boolean {
  if (TERMINAL.has(from)) return false;
  if (to === "exception") return from !== "label_created";
  if (to === "returned") return from === "exception";
  if (from === "exception") return to === "in_transit" || to === "out_for_delivery" || to === "delivered";
  // Hub-to-hub scans repeat "in_transit".
  const a = JOURNEY.indexOf(from), b = JOURNEY.indexOf(to);
  return b > a || (to === "in_transit" && from === "in_transit");
}

/** Builds the next event of a timeline, or throws conflict for an impossible step. */
export function nextEvent(events: readonly TrackingEvent[], status: TrackingStatus, at: string, location?: string): TrackingEvent {
  const current = events.at(-1)?.status;
  if (current && !canAdvance(current, status)) throw DomainError.conflict(`tracking cannot go from ${current} to ${status}`);
  return { at, status, ...(location ? { location } : {}), description: DESCRIPTIONS[status] };
}
