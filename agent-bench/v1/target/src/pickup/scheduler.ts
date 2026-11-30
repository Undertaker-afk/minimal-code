import { DomainError } from "../util/result";
import type { PickupRequest, PickupSchedule, PickupSlot } from "./types";

export interface SlotCapacity {
  slot: PickupSlot;
  maxPickups: number;
  cutoffHourUtc: number; // bookings after this hour for same day roll to next day
}

export const DEFAULT_CAPACITIES: readonly SlotCapacity[] = [
  { slot: "morning", maxPickups: 8, cutoffHourUtc: 6 },
  { slot: "afternoon", maxPickups: 12, cutoffHourUtc: 11 },
  { slot: "evening", maxPickups: 6, cutoffHourUtc: 15 },
];

export function slotWindow(slot: PickupSlot, base: Date): { earliest: string; latest: string } {
  const d = new Date(base);
  d.setUTCHours(0, 0, 0, 0);
  const day = d.getTime();
  if (slot === "morning") return { earliest: new Date(day + 8 * 3600_000).toISOString(), latest: new Date(day + 12 * 3600_000).toISOString() };
  if (slot === "afternoon") return { earliest: new Date(day + 12 * 3600_000).toISOString(), latest: new Date(day + 17 * 3600_000).toISOString() };
  return { earliest: new Date(day + 17 * 3600_000).toISOString(), latest: new Date(day + 20 * 3600_000).toISOString() };
}

export function validateSlot(s: string): PickupSlot {
  if (s === "morning" || s === "afternoon" || s === "evening") return s;
  throw DomainError.invalid("invalid pickup slot", [{ path: "preferredSlot", message: "must be morning, afternoon, or evening" }]);
}

export function scheduleDay(now: Date, slot: PickupSlot, capacities: readonly SlotCapacity[]): Date {
  const cap = capacities.find((c) => c.slot === slot) ?? DEFAULT_CAPACITIES.find((c) => c.slot === slot)!;
  const hour = now.getUTCHours();
  const base = new Date(now);
  base.setUTCHours(0, 0, 0, 0);
  // If past cutoff, schedule for next day
  if (hour >= cap.cutoffHourUtc) {
    base.setUTCDate(base.getUTCDate() + 1);
  } else {
    base.setUTCDate(base.getUTCDate() + 1); // always at least next day
  }
  // Skip Sunday (0)
  if (base.getUTCDay() === 0) base.setUTCDate(base.getUTCDate() + 1);
  return base;
}

export class PickupScheduler {
  private readonly schedules = new Map<string, PickupSchedule>();
  private readonly byDaySlot = new Map<string, number>(); // "YYYY-MM-DD:slot" -> count
  private seq = 1;

  constructor(
    private readonly now: () => Date,
    private readonly capacities: readonly SlotCapacity[] = DEFAULT_CAPACITIES,
  ) {}

  schedule(req: PickupRequest): PickupSchedule {
    const slot = validateSlot(req.preferredSlot);
    const day = scheduleDay(this.now(), slot, this.capacities);
    const key = `${day.toISOString().slice(0, 10)}:${slot}`;
    const count = this.byDaySlot.get(key) ?? 0;
    const cap = this.capacities.find((c) => c.slot === slot)!;
    if (count >= cap.maxPickups) {
      throw DomainError.conflict(`pickup slot ${slot} is full for ${day.toISOString().slice(0, 10)}`);
    }
    const win = slotWindow(slot, day);
    const rec: PickupSchedule = {
      id: `pku_${this.seq++}`,
      address: `${req.address.line1}, ${req.address.city}`,
      slot,
      scheduledAt: win.earliest,
      carrier: req.carrier,
      status: "pending",
    };
    this.schedules.set(rec.id, rec);
    this.byDaySlot.set(key, count + 1);
    return { ...rec };
  }

  get(id: string): PickupSchedule {
    const r = this.schedules.get(id);
    if (!r) throw DomainError.notFound("pickup", id);
    return { ...r };
  }

  confirm(id: string): PickupSchedule {
    const r = this.require(id);
    if (r.status !== "pending") throw DomainError.conflict(`pickup ${id} is ${r.status}`);
    r.status = "confirmed";
    return { ...r };
  }

  cancel(id: string): PickupSchedule {
    const r = this.require(id);
    if (r.status === "completed") throw DomainError.conflict("completed pickup cannot be cancelled");
    if (r.status === "cancelled") return { ...r };
    r.status = "cancelled";
    // release capacity
    const day = r.scheduledAt.slice(0, 10);
    const key = `${day}:${r.slot}`;
    this.byDaySlot.set(key, Math.max(0, (this.byDaySlot.get(key) ?? 1) - 1));
    return { ...r };
  }

  complete(id: string, trackingNumber?: string): PickupSchedule {
    const r = this.require(id);
    if (r.status !== "confirmed" && r.status !== "pending") throw DomainError.conflict(`pickup ${id} is ${r.status}`);
    r.status = "completed";
    if (trackingNumber) r.trackingNumber = trackingNumber;
    return { ...r };
  }

  list(): PickupSchedule[] {
    return [...this.schedules.values()].map((r) => ({ ...r }));
  }

  private require(id: string): PickupSchedule {
    const r = this.schedules.get(id);
    if (!r) throw DomainError.notFound("pickup", id);
    return r;
  }
}