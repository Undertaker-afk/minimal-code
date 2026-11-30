import { describe, expect, test } from "bun:test";
import { COUNTRIES, countryByCode } from "../../src/shipping/countries";
import { dispatchDay, estimateDelivery } from "../../src/shipping/delivery-estimate";
import { packLines } from "../../src/shipping/parcel";
import { quoteRates } from "../../src/shipping/quote";
import { bracketPrice } from "../../src/shipping/rate-table";
import { zoneOf } from "../../src/shipping/zones";

const line = (category: string, qty: number) => ({ sku: `${category}-sku`, category, qty, unitPrice: 500 });
const monday = new Date("2026-01-05T09:00:00Z");

describe("countries and zones", () => {
  test("covers all 27 EU states plus CH, GB and NO", () => {
    expect(COUNTRIES).toHaveLength(30);
    expect(countryByCode("ch")).toEqual({ code: "CH", name: "Switzerland", zone: "non_eu" });
    expect(COUNTRIES.filter((c) => c.zone === "domestic").map((c) => c.code)).toEqual(["DE"]);
  });

  test("maps neighbours to eu1 and the rest of the EU to eu2", () => {
    expect(zoneOf("AT")).toBe("eu1");
    expect(zoneOf("pt")).toBe("eu2");
    expect(zoneOf("US")).toBeUndefined();
  });
});

describe("parcel", () => {
  test("weighs lines by category and picks the smallest carton", () => {
    const p = packLines([line("tea", 2), line("snacks", 1)]);
    expect(p.boxes.map((b) => b.box)).toEqual(["S"]);
    expect(p.weightGrams).toBe(2 * 120 + 100 + 150);
  });

  test("bills volumetric weight for bulky but light goods", () => {
    const [box] = packLines([line("kitchen", 2)]).boxes;
    expect(box.box).toBe("M");
    expect(box.chargeableGrams).toBe(box.volumetricGrams);
    expect(box.chargeableGrams).toBeGreaterThan(box.grossGrams);
  });

  test("splits heavy orders over several XL cartons within the carrier limit", () => {
    const p = packLines([line("kitchen", 80)]);
    expect(p.boxes.length).toBeGreaterThan(1);
    expect(p.boxes.every((b) => b.box === "XL" && b.grossGrams <= 31_500)).toBe(true);
  });

  test("rejects an empty order", () => {
    expect(() => packLines([])).toThrow("empty");
  });
});

describe("rates", () => {
  test("bracket prices rise with weight and are missing for unserved zones", () => {
    expect(bracketPrice("dhl-standard", "domestic", 2000)).toBe(499);
    expect(bracketPrice("dhl-standard", "domestic", 2001)).toBe(599);
    expect(bracketPrice("gls-business", "non_eu", 500)).toBeUndefined();
    expect(bracketPrice("dhl-standard", "domestic", 40_000)).toBeUndefined();
  });

  test("quotes every serving carrier, cheapest first", () => {
    const rates = quoteRates({ country: "DE", lines: [line("tea", 1)] }, monday);
    expect(rates.map((r) => r.id)).toEqual(["gls-business", "dpd-classic", "dhl-standard", "ups-express"]);
    expect(rates[0]).toMatchObject({ carrier: "GLS", price: 429, minDays: 1, maxDays: 3, earliest: "2026-01-06", latest: "2026-01-08" });
  });

  test("non-EU destinations only get carriers that clear customs", () => {
    expect(quoteRates({ country: "CH", lines: [line("tea", 1)] }, monday).map((r) => r.carrier)).toEqual(["DHL", "UPS"]);
    expect(quoteRates({ country: "US", lines: [line("tea", 1)] }, monday)).toEqual([]);
  });

  test("multi-carton shipments are priced per carton", () => {
    const one = quoteRates({ country: "DE", lines: [line("kitchen", 10)] }, monday).find((r) => r.id === "dhl-standard")!;
    const many = quoteRates({ country: "DE", lines: [line("kitchen", 80)] }, monday).find((r) => r.id === "dhl-standard")!;
    expect(many.price).toBeGreaterThanOrEqual(one.price * 2);
  });
});

describe("delivery estimates", () => {
  test("orders after the cutoff or on weekends dispatch the next business day", () => {
    expect(dispatchDay(new Date("2026-01-05T13:59:00Z")).toISOString().slice(0, 10)).toBe("2026-01-05");
    expect(dispatchDay(new Date("2026-01-05T14:00:00Z")).toISOString().slice(0, 10)).toBe("2026-01-06");
    expect(dispatchDay(new Date("2026-01-10T09:00:00Z")).toISOString().slice(0, 10)).toBe("2026-01-12");
  });

  test("skips weekends and fixed holidays", () => {
    // Friday 2026-12-18 + 4 business days: 21, 22, 23, (24/25/26 holidays), 28
    expect(estimateDelivery(new Date("2026-12-18T08:00:00Z"), [1, 4])).toEqual({ earliest: "2026-12-21", latest: "2026-12-28" });
    // Thursday 2026-04-30: Friday May 1 is a holiday
    expect(estimateDelivery(new Date("2026-04-30T08:00:00Z"), [1, 1]).earliest).toBe("2026-05-04");
  });
});
