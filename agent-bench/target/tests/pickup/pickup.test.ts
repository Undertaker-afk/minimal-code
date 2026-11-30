import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createPickupModule } from "../../src/pickup";
import { PickupScheduler, validateSlot, slotWindow, scheduleDay, DEFAULT_CAPACITIES } from "../../src/pickup/scheduler";
import { ManualClock } from "../../src/util/clock";
import { createPlatform } from "../../src/platform/platform";
import { DomainError } from "../../src/util/result";

const baseReq = {
  address: { line1: "Hauptstraße 1", city: "Berlin", postalCode: "10115", country: "DE" },
  preferredSlot: "morning" as const,
  items: [{ sku: "tea", qty: 1 }],
  carrier: "DHL",
};

describe("pickup scheduler", () => {
  function setup(at = "2026-01-05T08:00:00Z") {
    const clock = new ManualClock(at);
    return new PickupScheduler(() => clock.now());
  }

  test("schedules a pickup", () => {
    const s = setup();
    const rec = s.schedule(baseReq);
    expect(rec.id).toMatch(/^pku_/);
    expect(rec.status).toBe("pending");
    expect(rec.slot).toBe("morning");
  });

  test("confirm and complete flow", () => {
    const s = setup();
    const rec = s.schedule(baseReq);
    const confirmed = s.confirm(rec.id);
    expect(confirmed.status).toBe("confirmed");
    const done = s.complete(rec.id, "TRK123");
    expect(done.status).toBe("completed");
    expect(done.trackingNumber).toBe("TRK123");
  });

  test("cancel releases capacity", () => {
    const clock = new ManualClock("2026-01-05T08:00:00Z");
    const s = new PickupScheduler(() => clock.now(), [{ slot: "morning", maxPickups: 1, cutoffHourUtc: 6 }]);
    const a = s.schedule(baseReq);
    expect(() => s.schedule(baseReq)).toThrow(DomainError); // full
    s.cancel(a.id);
    const b = s.schedule(baseReq);
    expect(b.status).toBe("pending");
  });

  test("cannot cancel completed pickup", () => {
    const s = setup();
    const rec = s.schedule(baseReq);
    s.confirm(rec.id);
    s.complete(rec.id);
    expect(() => s.cancel(rec.id)).toThrow(DomainError);
  });

  test("confirming non-pending throws", () => {
    const s = setup();
    const rec = s.schedule(baseReq);
    s.confirm(rec.id);
    expect(() => s.confirm(rec.id)).toThrow(DomainError);
  });

  test("get unknown throws", () => {
    const s = setup();
    expect(() => s.get("nope")).toThrow(DomainError);
  });

  test("list returns all", () => {
    const s = setup();
    s.schedule(baseReq);
    s.schedule({ ...baseReq, preferredSlot: "afternoon" });
    expect(s.list()).toHaveLength(2);
  });
});

describe("pickup helpers", () => {
  test("validateSlot accepts valid, rejects invalid", () => {
    expect(validateSlot("morning")).toBe("morning");
    expect(() => validateSlot("nope")).toThrow(DomainError);
  });

  test("slotWindow returns ISO window", () => {
    const w = slotWindow("morning", new Date("2026-01-06T00:00:00Z"));
    expect(w.earliest).toContain("2026-01-06T08:00:00");
    expect(w.latest).toContain("2026-01-06T12:00:00");
  });

  test("scheduleDay moves past cutoff and skips Sunday", () => {
    // 2026-01-04 is a Sunday; scheduling on Sat 2026-01-03 after cutoff should push
    const d = scheduleDay(new Date("2026-01-03T12:00:00Z"), "morning", DEFAULT_CAPACITIES);
    expect(d.getUTCDay()).not.toBe(0);
  });
});

describe("pickup module", () => {
  test("createPickupModule exposes scheduler", () => {
    const p = createPlatform(createDeps(), { clock: new ManualClock("2026-01-05T08:00:00Z") });
    const mod = createPickupModule(p);
    const rec = mod.scheduler.schedule(baseReq);
    expect(rec.id).toBe("pku_1");
  });
});
describe("pickup points", () => {
  test("register, get, list, deactivate", async () => {
    const { PickupPointStore } = await import("../../src/pickup/points");
    const store = new PickupPointStore();
    store.register({ id: "p1", name: "Locker A", address: { line1: "X", city: "Berlin", postalCode: "10115", country: "DE" }, carrier: "DHL", capacityPerSlot: 10, active: true });
    expect(store.get("p1").name).toBe("Locker A");
    expect(store.list().length).toBe(1);
    expect(store.list(true).length).toBe(1);
    store.deactivate("p1");
    expect(store.list(true).length).toBe(0);
  });
  test("duplicate and not found", async () => {
    const { PickupPointStore } = await import("../../src/pickup/points");
    const { DomainError } = await import("../../src/util/result");
    const store = new PickupPointStore();
    const p = { id: "p1", name: "Locker A", address: { line1: "X", city: "Berlin", postalCode: "10115", country: "DE" }, carrier: "DHL", capacityPerSlot: 10, active: true };
    store.register(p);
    expect(() => store.register(p)).toThrow(DomainError);
    expect(() => store.get("nope")).toThrow(DomainError);
  });
});

describe("pickup windows/cutoffs", () => {
  test("cutoffFor finds rules", async () => {
    const { cutoffFor, isBeforeCutoff, nextAvailableDay, slotLabel } = await import("../../src/pickup/windows");
    expect(cutoffFor("DHL", "morning")?.cutoffHourUtc).toBe(7);
    expect(cutoffFor("UNKNOWN", "morning")).toBeUndefined();
    expect(slotLabel("morning")).toBe("08:00–12:00");
    expect(slotLabel("evening")).toBe("17:00–20:00");
  });
  test("isBeforeCutoff and nextAvailableDay", async () => {
    const { cutoffFor, isBeforeCutoff, nextAvailableDay } = await import("../../src/pickup/windows");
    const rule = cutoffFor("DHL", "morning")!;
    expect(isBeforeCutoff(new Date("2026-01-05T06:00:00Z"), rule)).toBe(true);
    expect(isBeforeCutoff(new Date("2026-01-05T07:00:00Z"), rule)).toBe(false);
    const next = nextAvailableDay(new Date("2026-01-05T07:00:00Z"), rule);
    expect(next.getUTCDay()).not.toBe(0);
  });
});
