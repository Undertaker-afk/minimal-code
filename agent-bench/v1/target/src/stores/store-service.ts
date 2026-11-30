import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import type { Cents } from "../money";
import { isoDay } from "../util/dates";
import type { Platform } from "../platform/platform";

/** Opening hour interval for a single day. */
export interface OpeningHour {
  dayOfWeek: number; // 0=Monday .. 6=Sunday
  opens: string; // "HH:MM" 24h
  closes: string; // "HH:MM" 24h
}

/** Store schedule with timezone-aware opening hours and holidays. */
export interface StoreSchedule {
  timezone: string;
  openingHours: OpeningHour[]; // one entry per day of week
  holidays: ReadonlySet<string>; // YYYY-MM-DD dates the store is closed
}

export type StoreId = string;

/** Minimal store record visible to the API. */
export interface StoreRecord {
  id: StoreId;
  name: string;
  address: string;
  schedule: StoreSchedule;
}

/** Errors for the store domain. */
export class StoreError extends DomainError {
  constructor(kind: "invalid" | "not_found" | "conflict" | "unauthorized" | "forbidden" | "rate_limited" | "too_large" | "unprocessable", message: string, issues: { path: string; message: string }[] = []) {
    super(kind, message, issues);
  }
}

export class StoreNotFoundError extends StoreError {
  constructor(id: StoreId) {
    super("not_found", `store not found: ${id}`);
  }
}

export class StoreValidationError extends StoreError {
  constructor(issues: { path: string; message: string }[]) {
    super("invalid", "store validation failed", issues);
  }
}

export class StoreHoursError extends StoreError {
  constructor(message: string) {
    super("invalid", `store hours error: ${message}`);
  }
}

export interface StoreInventoryView {
  storeId: StoreId;
  sku: string;
  onHand: number;
  reserved: number;
  available: number;
}

/** Service managing physical stores, schedules and inventory views. */
export class StoreService {
  private stores = new Map<StoreId, StoreRecord>();
  private inventory = new Map<string, StoreInventoryView[]>(); // sku -> views per store
  private ids = new IdSequence("store");

  constructor() {
    // seed with a default store
    this.create({
      name: "Main Street Store",
      address: "123 Main St",
      schedule: {
        timezone: "America/New_York",
        openingHours: [
          { dayOfWeek: 0, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 1, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 2, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 3, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 4, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 5, opens: "09:00", closes: "18:00" },
          { dayOfWeek: 6, opens: "10:00", closes: "17:00" },
        ],
        holidays: new Set(),
      },
    });
  }

  create(input: { name: string; address: string; schedule: StoreSchedule }): StoreRecord {
    const id = this.ids.take();
    const record: StoreRecord = {
      id,
      name: input.name,
      address: input.address,
      schedule: input.schedule,
    };
    this.stores.set(id, record);
    return record;
  }

  get(id: StoreId): StoreRecord {
    const s = this.stores.get(id);
    if (!s) throw new StoreNotFoundError(id);
    return s;
  }

  list(): StoreRecord[] {
    return Array.from(this.stores.values());
  }

  /** Inventory view for a SKU at a specific store. */
  inventoryAt(storeId: StoreId, sku: string): StoreInventoryView {
    const views = this.inventory.get(sku) ?? [];
    const v = views.find((v) => v.storeId === storeId);
    if (v) return v;
    // return zero inventory view
    return { storeId, sku, onHand: 0, reserved: 0, available: 0 };
  }

  setInventory(views: StoreInventoryView[]): void {
    for (const v of views) {
      const existing = this.inventory.get(v.sku) ?? [];
      const idx = existing.findIndex((e) => e.storeId === v.storeId);
      if (idx >= 0) existing[idx] = v;
      else existing.push(v);
      this.inventory.set(v.sku, existing);
    }
  }

  /** Check if store is open at the given time (platform clock). */
  isOpenAt(storeId: StoreId, at?: Date): boolean {
    const store = this.stores.get(storeId);
    if (!store) return false;
    const schedule = store.schedule;
    const date = at ?? new Date();
    // compute day of week (0=Monday, 6=Sunday)
    const day = date.getUTCDay();
    const dow = (day + 6) % 7; // normalize to 0=Monday .. 6=Sunday
    // check holidays
    const iso = isoDay(date);
    if (schedule.holidays.has(iso)) return false;
    // find opening hours for this day
    const oh = schedule.openingHours.find((oh) => oh.dayOfWeek === dow);
    if (!oh) return false; // no hours defined for this day
    const nowMinutes = date.getUTCHours() * 60 + date.getUTCMinutes();
    const openMinutes = parseInt(oh.opens.split(":")[0]) * 60 + parseInt(oh.opens.split(":")[1]);
    const closeMinutes = parseInt(oh.closes.split(":")[0]) * 60 + parseInt(oh.closes.split(":")[1]);
    return nowMinutes >= openMinutes && nowMinutes < closeMinutes;
  }

  /** Validate opening hour spec. */
  validateSchedule(schedule: StoreSchedule): { ok: boolean; issues: { path: string; message: string }[] } {
    const issues: { path: string; message: string }[] = [];
    // check each day has hours
    const daysCovered = new Set<number>();
    for (const oh of schedule.openingHours) {
      daysCovered.add(oh.dayOfWeek);
    }
    for (let d = 0; d < 7; d++) {
      if (!daysCovered.has(d)) {
        issues.push({ path: "openingHours", message: `missing opening hours for day ${d}` });
      }
    }
    // check no overnight gaps that span closing->opening next day
    // (simple check: close must be after open same day)
    for (const oh of schedule.openingHours) {
      const openMins = parseInt(oh.opens.split(":")[0]) * 60 + parseInt(oh.opens.split(":")[1]);
      const closeMins = parseInt(oh.closes.split(":")[0]) * 60 + parseInt(oh.closes.split(":")[1]);
      if (closeMins <= openMins) {
        issues.push({ path: `openingHours[${oh.dayOfWeek}]`, message: `close time must be after open time` });
      }
    }
    return { ok: issues.length === 0, issues };
  }
}