import { DomainError } from "../util/result";
import type { CarrierId, TrackingEvent, TrackingStatus, NormalizedTracking } from "./types";

const TRANSITIONS: Readonly<Record<TrackingStatus, readonly TrackingStatus[]>> = {
  label_created: ["picked_up", "exception"],
  picked_up: ["in_transit", "exception", "returned"],
  in_transit: ["out_for_delivery", "delivered", "exception", "returned"],
  out_for_delivery: ["delivered", "exception", "returned"],
  delivered: [],
  exception: ["in_transit", "returned"],
  returned: [],
};

const DESCRIPTIONS: Readonly<Record<TrackingStatus, string>> = {
  label_created: "Shipping label created",
  picked_up: "Parcel picked up by carrier",
  in_transit: "In transit",
  out_for_delivery: "Out for delivery",
  delivered: "Delivered",
  exception: "Delivery exception",
  returned: "Returned to sender",
};

export function canAdvance(from: TrackingStatus | undefined, to: TrackingStatus): boolean {
  if (!from) return true;
  return TRANSITIONS[from].includes(to);
}

export function normalizeStatus(raw: string): TrackingStatus {
  const map: Record<string, TrackingStatus> = {
    label_created: "label_created", created: "label_created",
    picked_up: "picked_up", pickup: "picked_up", collected: "picked_up",
    in_transit: "in_transit", transit: "in_transit", on_the_way: "in_transit",
    out_for_delivery: "out_for_delivery", delivery: "out_for_delivery",
    delivered: "delivered",
    exception: "exception", failed: "exception", delay: "exception", error: "exception",
    returned: "returned", return: "returned", return_to_sender: "returned",
  };
  const key = raw.trim().toLowerCase().replace(/[\s-]+/g, "_");
  const status = map[key];
  if (!status) throw DomainError.invalid(`unknown tracking status: "${raw}"`);
  return status;
}

export function trackingEvent(at: string, rawStatus: string, location?: string): TrackingEvent {
  const status = normalizeStatus(rawStatus);
  return { at, status, location, description: DESCRIPTIONS[status], rawStatus };
}

export function nextEvent(current: TrackingStatus | undefined, status: TrackingStatus, at: string, location?: string): TrackingEvent {
  if (current && !canAdvance(current, status)) {
    throw DomainError.conflict(`cannot advance ${String(current)} → ${String(status)}`);
  }
  return { at, status, location, description: DESCRIPTIONS[status] };
}

export function buildNormalized(carrier: CarrierId, trackingNumber: string, events: TrackingEvent[]): NormalizedTracking {
  const sorted = [...events].sort((a, b) => a.at.localeCompare(b.at));
  return { carrier, trackingNumber, status: sorted[sorted.length - 1]?.status ?? "label_created", events: sorted, lastUpdated: new Date().toISOString() };
}

export function checkTransition(from: TrackingStatus, to: TrackingStatus): boolean {
  return TRANSITIONS[from].includes(to);
}