import type { Cents } from "../money";

/** 0=Monday .. 6=Sunday, ISO weekday convention used throughout the store domain. */
export type DayOfWeek = 0 | 1 | 2 | 3 | 4 | 5 | 6;

export const DAY_NAMES: Readonly<Record<DayOfWeek, string>> = {
  0: "Monday",
  1: "Tuesday",
  2: "Wednesday",
  3: "Thursday",
  4: "Friday",
  5: "Saturday",
  6: "Sunday",
};

export function isDayOfWeek(n: number): n is DayOfWeek {
  return Number.isInteger(n) && n >= 0 && n <= 6;
}

/** Opening hour interval for a single day. Times are local wall-clock in the store timezone. */
export interface OpeningHour {
  dayOfWeek: DayOfWeek;
  opens: string; // "HH:MM" 24h
  closes: string; // "HH:MM" 24h
}

/** A one-off override for a specific calendar date (YYYY-MM-DD in store timezone). */
export interface ScheduleOverride {
  date: string; // YYYY-MM-DD
  closed?: boolean;
  opens?: string;
  closes?: string;
  reason?: string;
}

/** Store schedule with timezone-aware opening hours and holidays. */
export interface StoreSchedule {
  timezone: string;
  openingHours: OpeningHour[]; // one entry per day of week
  holidays: ReadonlySet<string>; // YYYY-MM-DD dates the store is closed
  overrides?: ScheduleOverride[];
}

export type StoreId = string;
export type StoreStatus = "active" | "inactive" | "temporarily_closed";

export interface StoreAddress {
  line1: string;
  line2?: string;
  city: string;
  region?: string;
  postalCode: string;
  country: string; // ISO 3166-1 alpha-2
}

export interface StoreContact {
  phone?: string;
  email?: string;
}

export interface StoreCapabilities {
  pickup: boolean;
  returns: boolean;
  shipFromStore: boolean;
  localDelivery: boolean;
}

/** Minimal store record visible to the API. */
export interface StoreRecord {
  id: StoreId;
  name: string;
  address: string;
  schedule: StoreSchedule;
  status: StoreStatus;
  code?: string;
  structuredAddress?: StoreAddress;
  contact?: StoreContact;
  capabilities?: StoreCapabilities;
  openedAt?: string; // ISO date
  tags: string[];
}

export interface CreateStoreInput {
  name: string;
  address: string;
  schedule: StoreSchedule;
  code?: string;
  structuredAddress?: StoreAddress;
  contact?: StoreContact;
  capabilities?: Partial<StoreCapabilities>;
  openedAt?: string;
  tags?: string[];
}

export interface UpdateStorePatch {
  name?: string;
  address?: string;
  schedule?: StoreSchedule;
  status?: StoreStatus;
  code?: string;
  structuredAddress?: StoreAddress;
  contact?: StoreContact;
  capabilities?: Partial<StoreCapabilities>;
  openedAt?: string | null;
  tags?: string[];
}

export interface StoreInventoryView {
  storeId: StoreId;
  sku: string;
  onHand: number;
  reserved: number;
  available: number;
  /** Optional aisle/bin for in-store picking. */
  location?: string;
  /** Last time this view was reconciled from the WMS. */
  asOf?: string;
}

export interface InventoryAdjustment {
  storeId: StoreId;
  sku: string;
  deltaOnHand?: number;
  deltaReserved?: number;
  location?: string;
  reason?: string;
}

export interface StoreSearchFilter {
  status?: StoreStatus;
  tag?: string;
  q?: string;
  capability?: keyof StoreCapabilities;
}

/** A lightweight validation issue (distractor - not ValidationError). */
export interface ValidationIssue {
  path: string;
  message: string;
  code?: string;
  severity?: "warning" | "error";
}

export interface ValidationResult {
  ok: boolean;
  issues: ValidationIssue[];
}

export interface StoreOpenStatus {
  storeId: StoreId;
  isOpen: boolean;
  at: string;
  timezone: string;
  localDay: string;
  localTime: string;
  opensAt?: string;
  closesAt?: string;
  reason?: "holiday" | "override_closed" | "outside_hours" | "no_hours" | "inactive";
}
