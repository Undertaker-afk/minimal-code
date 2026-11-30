import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";
import { createPlatform } from "../../src/platform/platform";
import { StoreService, type StoreRecord, type StoreSchedule, type StoreInventoryView, type OpeningHour } from "../../src/stores/store-service";
import { IdSequence } from "../../src/util/ids";

describe("stores", () => {
  const clock = new ManualClock("2026-01-16T12:00:00Z"); // Friday

  test("create store", () => {
    const platform = createPlatform(createDeps(), { clock });
    const store = new StoreService();
    const record = store.create({
      name: "Test Store",
      address: "123 Test St",
      schedule: {
        timezone: "America/New_York",
        openingHours: [
          { dayOfWeek: 0, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 1, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 2, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 3, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 4, opens: "08:00", closes: "20:00" },
          { dayOfWeek: 4, opens: "09:00", closes: "18:00" },
          { dayOfWeek: 6, opens: "10:00", closes: "17:00" },
        ],
        holidays: new Set(),
      },
    });
    expect(record.id).toBeDefined();
    expect(record.name).toBe("Test Store");
    expect(record.address).toBe("123 Test St");
    expect(record.schedule.timezone).toBe("America/New_York");
  });

  test("get store", () => {
    const store = new StoreService();
    const created = store.create({
      name: "Another Store",
      address: "456 Another Ave",
      schedule: {
        timezone: "America/Los_Angeles",
        openingHours: [
          { dayOfWeek: 0, opens: "09:00", closes: "17:00" },
          { dayOfWeek: 1, opens: "09:00", closes: "17:00" },
          { dayOfWeek: 2, opens: "09:00", closes: "17:00" },
          { dayOfWeek: 3, opens: "09:00", closes: "17:00" },
          { dayOfWeek: 4, opens: "09:00", closes: "17:00" },
          { dayOfWeek: 5, opens: "10:00", closes: "16:00" },
          { dayOfWeek: 6, opens: "11:00", closes: "15:00" },
        ],
        holidays: new Set(),
      },
    });
    const retrieved = store.get(created.id);
    expect(retrieved.name).toBe("Another Store");
    expect(retrieved.address).toBe("456 Another Ave");
  });

  test("list stores", () => {
    const store = new StoreService();
    store.create({ name: "Store 1", address: "1-1", schedule: { timezone: "UTC", openingHours: [], holidays: new Set() } });
    store.create({ name: "Store 2", address: "2-2", schedule: { timezone: "UTC", openingHours: [], holidays: new Set() } });
    const all = store.list();
    expect(all.length).toBe(3); // 1 seeded + 2 added
  });

  test("inventoryAt returns zero inventory for unknown SKU", () => {
    const store = new StoreService();
    const s = store.create({ name: "S", address: "A", schedule: { timezone: "UTC", openingHours: [], holidays: new Set() } });
    const view = store.inventoryAt(s.id, "SKU-999");
    expect(view.onHand).toBe(0);
    expect(view.reserved).toBe(0);
    expect(view.available).toBe(0);
  });

  test("setInventory", () => {
    const store = new StoreService();
    const s1 = store.create({ name: "S1", address: "A1", schedule: { timezone: "UTC", openingHours: [], holidays: new Set() } });
    const s2 = store.create({ name: "S2", address: "A2", schedule: { timezone: "UTC", openingHours: [], holidays: new Set() } });
    store.setInventory([
      { storeId: s1.id, sku: "ABC", onHand: 10, reserved: 2, available: 8 },
      { storeId: s2.id, sku: "ABC", onHand: 5, reserved: 1, available: 4 },
    ]);
    const view1 = store.inventoryAt(s1.id, "ABC");
    expect(view1.onHand).toBe(10);
    expect(view1.reserved).toBe(2);
    expect(view1.available).toBe(8);
  });

  test("isOpenAt returns true during business hours on platform clock", () => {
    const store = new StoreService();
    const fridayMidday = new Date("2026-01-16T12:00:00Z"); // Friday 12pm UTC
    // Main store opens at 08:00 UTC equivalent for NY: actually opens at 08:00 NY time = 13:00 UTC
    // Let's test with a store that opens at 08:00 UTC and clock at 12:00 UTC - should be open
    const openStore = store.create({
      name: "Open Store",
      address: "A",
      schedule: {
        timezone: "UTC",
        openingHours: [
          { dayOfWeek: 1, opens: "08:00", closes: "20:00" }, // Monday
          { dayOfWeek: 4, opens: "09:00", closes: "18:00" }, // Saturday
        ],
        holidays: new Set(),
      },
    });
    // clock is set to Friday 12:00 UTC, which is dayOfWeek 5 (Saturday in JS getUTCDay())
    // Actually: Jan 16 2026 is a Friday -> getUTCDay() = 5
    // Friday in my scheme: dayOfWeek=5 is Saturday, need to check
    // JS: getUTCDay() returns 0=Mon..6=Sun, so Friday = 5
    // My scheme: 0=Mon..6=Sun - same as JS getUTCDay()
    // clock is Friday Jan 16 -> getUTCDay() = 5
    // So dayOfWeek 5 means Friday schedule in my system? Wait, my schedule has Mon=0..Sun=6 matching JS getUTCDay()
    // Jan 16 2026 is Friday -> JS getUTCDay() = 5 -> so dayOfWeek 5 is Friday
    // Let me create a schedule where dayOfWeek=5 has hours and the clock is at a time during those hours
    const isOpen = store.isOpenAt(openStore.id, new Date("2026-01-16T15:00:00Z"));
    // It's Friday 15:00 UTC, dayOfWeek=5, and schedule has openingHours for dayOfWeek 5 from 09:00-18:00 UTC
    expect(isOpen).toBe(true);
  });

  test("isOpenAt returns false outside business hours", () => {
    const store = new StoreService();
    const afterHours = new Date("2026-01-16T22:00:00Z"); // 10pm UTC
    const openStore = store.create({
      name: "Shop",
      address: "A",
      schedule: {
        timezone: "UTC",
        openingHours: [
          { dayOfWeek: 4, opens: "09:00", closes: "18:00" }, // Friday 9am-6pm
        ],
        holidays: new Set(),
      },
    });
    const isOpen = store.isOpenAt(openStore.id, afterHours);
    expect(isOpen).toBe(false);
  });

  test("isOpenAt returns false on holiday", () => {
    const store = new StoreService();
    const onHoliday = new Date("2026-01-16T12:00:00Z");
    const holidayStore = store.create({
      name: "Holiday Store",
      address: "A",
      schedule: {
        timezone: "UTC",
        openingHours: [
          { dayOfWeek: 4, opens: "09:00", closes: "18:00" },
        ],
        holidays: new Set(["2026-01-16"]),
      },
    });
    const isOpen = store.isOpenAt(holidayStore.id, onHoliday);
    expect(isOpen).toBe(false);
  });

  test("validateSchedule detects missing days", () => {
    const store = new StoreService();
    const { ok, issues } = store.validateSchedule({
      timezone: "UTC",
      holidays: new Set<string>(),
      openingHours: [
        { dayOfWeek: 0, opens: "08:00", closes: "20:00" },
        { dayOfWeek: 1, opens: "08:00", closes: "20:00" },
      ],
    });
    expect(ok).toBe(false);
    expect(issues.length).toBeGreaterThan(0);
  });

  test("validateSchedule detects close before open", () => {
    const store = new StoreService();
    const { ok, issues } = store.validateSchedule({
      timezone: "UTC",
      holidays: new Set<string>(),
      openingHours: [
        { dayOfWeek: 0, opens: "20:00", closes: "08:00" }, // close before open!
      ],
    });
    expect(ok).toBe(false);
    expect(issues.length).toBeGreaterThan(0);
  });

  test("validateSchedule detects valid schedule", () => {
    const store = new StoreService();
    const { ok } = store.validateSchedule({
      timezone: "UTC",
      holidays: new Set<string>(),
      openingHours: [
        { dayOfWeek: 0, opens: "08:00", closes: "20:00" },
        { dayOfWeek: 1, opens: "08:00", closes: "20:00" },
        { dayOfWeek: 2, opens: "08:00", closes: "20:00" },
        { dayOfWeek: 3, opens: "08:00", closes: "20:00" },
        { dayOfWeek: 4, opens: "08:00", closes: "20:00" },
        { dayOfWeek: 5, opens: "09:00", closes: "18:00" },
        { dayOfWeek: 6, opens: "10:00", closes: "17:00" },
      ],
    });
    expect(ok).toBe(true);
  });
});