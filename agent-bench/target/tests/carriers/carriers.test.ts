import { describe, expect, test } from "bun:test";
import { packLines, bracketPrice } from "../../src/carriers/parcel";
import { normalizeStatus, trackingEvent, nextEvent, canAdvance, buildNormalized } from "../../src/carriers/tracking";
import { generateTrackingNumber, planLabel } from "../../src/carriers/labels";
import { parseRateCardCsv, lookupRate } from "../../src/carriers/rate-cards";
import { CarrierAccountStore } from "../../src/carriers/accounts";
import { CARRIERS, serviceById, zoneOf } from "../../src/carriers/carriers";
import { DomainError } from "../../src/util/result";

describe("parcel packing", () => {
  test("packs small order in single box", () => {
    const p = packLines([{ sku: "tea", qty: 2 }]);
    expect(p.boxes).toHaveLength(1);
    expect(p.weightGrams).toBeGreaterThan(0);
    expect(p.chargeableGrams).toBeGreaterThanOrEqual(p.weightGrams);
  });
  test("empty order throws", () => {
    expect(() => packLines([])).toThrow();
  });
  test("heavy order splits into multiple boxes", () => {
    const p = packLines([{ sku: "kitchen", qty: 80 }]);
    expect(p.boxes.length).toBeGreaterThan(1);
    expect(p.boxes.every((b) => b.grossGrams <= 31_500)).toBe(true);
  });
});

describe("bracketPrice", () => {
  test("returns price for known service/zone/weight", () => {
    expect(bracketPrice("dhl-standard", "domestic", 500)).toBe(499);
    expect(bracketPrice("dhl-standard", "domestic", 2000)).toBe(499);
    expect(bracketPrice("dhl-standard", "domestic", 2001)).toBe(599);
  });
  test("returns undefined for unknown service/zone", () => {
    expect(bracketPrice("nope", "domestic", 500)).toBeUndefined();
    expect(bracketPrice("dhl-standard", "mars", 500)).toBeUndefined();
  });
  test("oversized returns undefined", () => {
    expect(bracketPrice("dhl-standard", "domestic", 40000)).toBeUndefined();
  });
});

describe("tracking normalization", () => {
  test("normalizes common status strings", () => {
    expect(normalizeStatus("in_transit")).toBe("in_transit");
    expect(normalizeStatus("IN TRANSIT")).toBe("in_transit");
    expect(normalizeStatus("delivered")).toBe("delivered");
    expect(normalizeStatus("PICKUP")).toBe("picked_up");
  });
  test("unknown status throws", () => {
    expect(() => normalizeStatus("teleported")).toThrow(DomainError);
  });
  test("transition rules", () => {
    expect(canAdvance("label_created", "picked_up")).toBe(true);
    expect(canAdvance("delivered", "in_transit")).toBe(false);
    expect(canAdvance(undefined, "label_created")).toBe(true);
  });
  test("nextEvent enforces transitions", () => {
    const e = nextEvent(undefined, "label_created", "2026-01-01T00:00:00Z");
    expect(e.status).toBe("label_created");
    expect(() => nextEvent("delivered", "in_transit", "2026-01-02T00:00:00Z")).toThrow(DomainError);
  });
  test("trackingEvent normalizes raw status", () => {
    const e = trackingEvent("2026-01-01T00:00:00Z", "out_for_delivery", "Berlin");
    expect(e.status).toBe("out_for_delivery");
    expect(e.location).toBe("Berlin");
    expect(e.rawStatus).toBe("out_for_delivery");
  });
  test("buildNormalized sorts events", () => {
    const events = [
      trackingEvent("2026-01-02T00:00:00Z", "delivered"),
      trackingEvent("2026-01-01T00:00:00Z", "picked_up"),
    ];
    const n = buildNormalized("DHL", "JD123", events);
    expect(n.events[0].status).toBe("picked_up");
    expect(n.status).toBe("delivered");
  });
});

describe("labels", () => {
  test("generateTrackingNumber is deterministic per seed", () => {
    expect(generateTrackingNumber("DHL", 42)).toBe(generateTrackingNumber("DHL", 42));
    expect(generateTrackingNumber("DHL", 42)).not.toBe(generateTrackingNumber("UPS", 42));
  });
  test("planLabel builds a plan", () => {
    const plan = planLabel({
      carrier: "DHL",
      serviceId: "dhl-standard",
      destination: { line1: "A", city: "Berlin", postalCode: "10115", country: "DE" },
      parcel: { boxes: [{ name: "S", grossGrams: 500, chargeableGrams: 500 }], weightGrams: 500, chargeableGrams: 500 },
    }, 1);
    expect(plan.carrier).toBe("DHL");
    expect(plan.labelFormat).toBe("pdf");
    expect(plan.estimatedCostCents).toBeGreaterThan(0);
    expect(plan.trackingNumber.startsWith("JD")).toBe(true);
  });
  test("planLabel rejects unknown service", () => {
    expect(() => planLabel({
      carrier: "DHL", serviceId: "nope",
      destination: { line1: "A", city: "B", postalCode: "1", country: "DE" },
      parcel: { boxes: [], weightGrams: 0, chargeableGrams: 0 },
    })).toThrow();
  });
  test("planLabel rejects carrier/service mismatch", () => {
    expect(() => planLabel({
      carrier: "UPS", serviceId: "dhl-standard",
      destination: { line1: "A", city: "B", postalCode: "10115", country: "DE" },
      parcel: { boxes: [{ name: "S", grossGrams: 100, chargeableGrams: 100 }], weightGrams: 100, chargeableGrams: 100 },
    })).toThrow();
  });
  test("planLabel rejects unsupported destination", () => {
    expect(() => planLabel({
      carrier: "DHL", serviceId: "dhl-standard",
      destination: { line1: "A", city: "B", postalCode: "1", country: "US" },
      parcel: { boxes: [{ name: "S", grossGrams: 100, chargeableGrams: 100 }], weightGrams: 100, chargeableGrams: 100 },
    })).toThrow();
  });
});

describe("rate card CSV", () => {
  test("parses valid CSV", () => {
    const csv = "serviceId,zone,minGrams,maxGrams,priceCents\ndhl-standard,domestic,0,2000,499\n";
    const rows = parseRateCardCsv(csv);
    expect(rows).toHaveLength(1);
    expect(rows[0].priceCents).toBe(499);
  });
  test("rejects missing column", () => {
    expect(() => parseRateCardCsv("serviceId,zone,priceCents\nx,domestic,1\n")).toThrow();
  });
  test("lookupRate finds matching bracket", () => {
    const rows = parseRateCardCsv("serviceId,zone,minGrams,maxGrams,priceCents\ndhl-standard,domestic,0,2000,499\ndhl-standard,domestic,2001,5000,599\n");
    expect(lookupRate(rows, "dhl-standard", "domestic", 1500)).toBe(499);
    expect(lookupRate(rows, "dhl-standard", "domestic", 3000)).toBe(599);
    expect(lookupRate(rows, "dhl-standard", "eu1", 1500)).toBeUndefined();
  });
  test("handles quoted CSV fields", () => {
    const csv = 'serviceId,zone,minGrams,maxGrams,priceCents\n"dhl-standard","domestic",0,2000,499\n';
    const rows = parseRateCardCsv(csv);
    expect(rows[0].serviceId).toBe("dhl-standard");
  });
});

describe("carrier accounts", () => {
  test("register, get, update, list", () => {
    const store = new CarrierAccountStore();
    store.register({ carrier: "DHL", accountNumber: "A1", active: true, contractRates: false, labelFormat: "pdf" });
    expect(store.get("DHL").accountNumber).toBe("A1");
    store.update("DHL", { active: false });
    expect(store.get("DHL").active).toBe(false);
    expect(store.list()).toHaveLength(1);
    expect(store.activeCarriers()).toEqual([]);
  });
  test("duplicate register throws", () => {
    const store = new CarrierAccountStore();
    store.register({ carrier: "DHL", accountNumber: "A1", active: true, contractRates: false, labelFormat: "pdf" });
    expect(() => store.register({ carrier: "DHL", accountNumber: "A2", active: true, contractRates: false, labelFormat: "pdf" })).toThrow(DomainError);
  });
  test("get unknown throws", () => {
    const store = new CarrierAccountStore();
    expect(() => store.get("UPS")).toThrow(DomainError);
  });
});

describe("carriers catalog", () => {
  test("known carriers and services", () => {
    expect(CARRIERS).toContain("DHL");
    expect(serviceById("dhl-standard")?.carrier).toBe("DHL");
    expect(serviceById("nope")).toBeUndefined();
  });
  test("zoneOf", () => {
    expect(zoneOf("DE")).toBe("domestic");
    expect(zoneOf("FR")).toBe("eu1");
    expect(zoneOf("US")).toBeUndefined();
  });
});