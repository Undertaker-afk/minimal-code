import type { PickupSlot } from "./types";

export interface CutoffRule {
  carrier: string;
  slot: PickupSlot;
  cutoffHourUtc: number;
  leadTimeMinutes: number;
}

export const DEFAULT_CUTOFFS: readonly CutoffRule[] = [
  { carrier: "DHL", slot: "morning", cutoffHourUtc: 7, leadTimeMinutes: 60 },
  { carrier: "DHL", slot: "afternoon", cutoffHourUtc: 12, leadTimeMinutes: 60 },
  { carrier: "DHL", slot: "evening", cutoffHourUtc: 16, leadTimeMinutes: 60 },
  { carrier: "DPD", slot: "morning", cutoffHourUtc: 6, leadTimeMinutes: 90 },
  { carrier: "DPD", slot: "afternoon", cutoffHourUtc: 11, leadTimeMinutes: 90 },
  { carrier: "UPS", slot: "morning", cutoffHourUtc: 8, leadTimeMinutes: 45 },
  { carrier: "UPS", slot: "afternoon", cutoffHourUtc: 13, leadTimeMinutes: 45 },
];

export function cutoffFor(carrier: string, slot: PickupSlot): CutoffRule | undefined {
  return DEFAULT_CUTOFFS.find((c) => c.carrier === carrier.toUpperCase() && c.slot === slot);
}

export function isBeforeCutoff(now: Date, rule: CutoffRule): boolean {
  return now.getUTCHours() < rule.cutoffHourUtc;
}

export function nextAvailableDay(now: Date, rule: CutoffRule): Date {
  const d = new Date(now);
  d.setUTCHours(0, 0, 0, 0);
  if (!isBeforeCutoff(now, rule)) d.setUTCDate(d.getUTCDate() + 1);
  d.setUTCDate(d.getUTCDate() + 1); // minimum next day
  while (d.getUTCDay() === 0) d.setUTCDate(d.getUTCDate() + 1);
  return d;
}

export function slotLabel(slot: PickupSlot): string {
  if (slot === "morning") return "08:00–12:00";
  if (slot === "afternoon") return "12:00–17:00";
  return "17:00–20:00";
}