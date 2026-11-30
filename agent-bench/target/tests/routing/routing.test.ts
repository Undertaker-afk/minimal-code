import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createRoutingModule } from "../../src/routing";
import { RoutePlanner, zoneForCountry, transitDays, estimateArrival, groupByZone } from "../../src/routing/planner";
import { ManualClock } from "../../src/util/clock";
import { createPlatform } from "../../src/platform/platform";
import { DomainError } from "../../src/util/result";

const baseOrders = [
  { orderId: "o1", country: "DE", city: "Berlin", postalCode: "10115", line1: "A" },
  { orderId: "o2", country: "DE", city: "Hamburg", postalCode: "20095", line1: "B" },
];

describe("route planner", () => {
  function setup(at = "2026-01-05T08:00:00Z") {
    const clock = new ManualClock(at);
    return new RoutePlanner(() => clock.now());
  }

  test("plans a route", () => {
    const p = setup();
    const r = p.plan(baseOrders);
    expect(r.id).toMatch(/^rt_/);
    expect(r.zone).toBe("domestic");
    expect(r.stops).toHaveLength(2);
    expect(r.status).toBe("planned");
    expect(r.carrier).toBe("DHL");
  });

  test("start and complete flow", () => {
    const p = setup();
    const r = p.plan(baseOrders);
    expect(p.start(r.id).status).toBe("in_progress");
    expect(p.complete(r.id).status).toBe("completed");
  });

  test("cannot complete planned route", () => {
    const p = setup();
    const r = p.plan(baseOrders);
    expect(() => p.complete(r.id)).toThrow(DomainError);
  });

  test("cannot start non-planned route", () => {
    const p = setup();
    const r = p.plan(baseOrders);
    p.start(r.id);
    expect(() => p.start(r.id)).toThrow(DomainError);
  });

  test("rejects empty orders", () => {
    const p = setup();
    expect(() => p.plan([])).toThrow(DomainError);
  });

  test("rejects mixed zones", () => {
    const p = setup();
    expect(() => p.plan([
      { orderId: "o1", country: "DE", city: "Berlin" },
      { orderId: "o2", country: "FR", city: "Paris" },
    ])).toThrow(DomainError);
  });

  test("rejects promisedDate before last arrival", () => {
    const p = setup();
    expect(() => p.plan(baseOrders, "2000-01-01")).toThrow(DomainError);
  });

  test("get unknown throws", () => {
    const p = setup();
    expect(() => p.get("nope")).toThrow(DomainError);
  });

  test("list returns planned routes", () => {
    const p = setup();
    p.plan(baseOrders);
    p.plan([{ orderId: "o3", country: "FR", city: "Paris" }]);
    expect(p.list()).toHaveLength(2);
  });
});

describe("routing helpers", () => {
  test("zoneForCountry", () => {
    expect(zoneForCountry("DE")).toBe("domestic");
    expect(zoneForCountry("FR")).toBe("eu1");
    expect(zoneForCountry("ES")).toBe("eu2");
    expect(zoneForCountry("CH")).toBe("non_eu");
    expect(zoneForCountry("US")).toBe("unknown");
  });

  test("transitDays", () => {
    expect(transitDays("domestic")).toBe(1);
    expect(transitDays("eu1")).toBe(3);
    expect(transitDays("eu2")).toBe(5);
    expect(transitDays("non_eu")).toBe(7);
  });

  test("estimateArrival skips Sunday", () => {
    // 2026-01-03 is Saturday; +1 day = Sunday -> should become Monday
    const d = estimateArrival(new Date("2026-01-03T00:00:00Z"), "domestic", 0);
    expect(d).not.toBe("2026-01-04");
  });

  test("groupByZone groups orders", () => {
    const g = groupByZone([
      { orderId: "1", country: "DE", city: "Berlin" },
      { orderId: "2", country: "FR", city: "Paris" },
      { orderId: "3", country: "DE", city: "Hamburg" },
    ]);
    expect(g.get("domestic")?.length).toBe(2);
    expect(g.get("eu1")?.length).toBe(1);
  });
});

describe("routing module", () => {
  test("createRoutingModule exposes planner", () => {
    const p = createPlatform(createDeps(), { clock: new ManualClock("2026-01-05T08:00:00Z") });
    const mod = createRoutingModule(p);
    const r = mod.planner.plan(baseOrders);
    expect(r.id).toBe("rt_1");
  });
});
describe("routing optimize", () => {
  test("nearestNeighborOrder returns all stops", async () => {
    const { nearestNeighborOrder, resequenceStops } = await import("../../src/routing/optimize");
    const stops = [
      { id: "a", address: { line1: "", city: "Paris", postalCode: "", country: "FR" }, zone: "eu1", estimatedArrival: "2026-01-10" },
      { id: "b", address: { line1: "", city: "Berlin", postalCode: "", country: "DE" }, zone: "domestic", estimatedArrival: "2026-01-08" },
      { id: "c", address: { line1: "", city: "Munich", postalCode: "", country: "DE" }, zone: "domestic", estimatedArrival: "2026-01-09" },
    ];
    const ordered = nearestNeighborOrder(stops);
    expect(ordered).toHaveLength(3);
    const resequenced = resequenceStops(stops);
    expect(resequenced).toHaveLength(3);
  });
});

describe("routing cutoffs", () => {
  test("policyFor and promisedDate", async () => {
    const { policyFor, promisedDate, assertPromisedDateFeasible } = await import("../../src/routing/cutoffs");
    const pol = policyFor("domestic", "DHL")!;
    expect(pol.cutoffHourUtc).toBe(16);
    expect(promisedDate(new Date("2026-01-05T10:00:00Z"), pol)).toBe("2026-01-06");
    expect(promisedDate(new Date("2026-01-05T17:00:00Z"), pol)).toBe("2026-01-07");
    expect(() => assertPromisedDateFeasible(new Date("2026-01-05T10:00:00Z"), "domestic", "DHL", "2026-01-01")).toThrow();
    expect(() => assertPromisedDateFeasible(new Date("2026-01-05T10:00:00Z"), "domestic", "DHL", "2026-01-06")).not.toThrow();
  });
});
