import { daysBetween } from "../util/dates";
import type { OrderStats, Segment } from "./types";

export interface SegmentRule {
  segment: Segment;
  matches(stats: OrderStats, now: Date): boolean;
}

export const DORMANT_AFTER_DAYS = 180;
export const VIP_MIN_TOTAL = 50_000; // €500
export const VIP_MIN_ORDERS = 10;

/** Rules are evaluated in order; the first match wins and "new" is the fallback. */
export const DEFAULT_RULES: SegmentRule[] = [
  {
    segment: "dormant",
    matches: (s, now) => s.count > 0 && s.lastOrderAt !== undefined && daysBetween(new Date(s.lastOrderAt), now) > DORMANT_AFTER_DAYS,
  },
  { segment: "vip", matches: (s) => s.total >= VIP_MIN_TOTAL || s.count >= VIP_MIN_ORDERS },
  { segment: "regular", matches: (s) => s.count >= 2 },
];

export const NO_ORDERS: OrderStats = { count: 0, total: 0 };

export class SegmentEngine {
  constructor(private readonly rules: readonly SegmentRule[] = DEFAULT_RULES) {}

  classify(stats: OrderStats, now: Date): Segment {
    return this.rules.find((r) => r.matches(stats, now))?.segment ?? "new";
  }
}
