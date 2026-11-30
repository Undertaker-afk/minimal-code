import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { normalizeAddress, addressFingerprint } from "../../src/addresses/normalize";
import { normalizePostalCode, hasPostalRule } from "../../src/addresses/postal-codes";
import { countryByCode, COUNTRIES, zoneOf, shippableCountryCodes } from "../../src/addresses/countries";
import { StubGeocoder, haversineKm } from "../../src/addresses/geocode";
import { AddressStore } from "../../src/addresses/store";
import { createPlatform } from "../../src/platform/platform";
import { ManualClock } from "../../src/util/clock";
import { DomainError } from "../../src/util/result";

describe("postal codes", () => {
  test("normalizes German 5-digit codes", () => {
    expect(normalizePostalCode("DE", " 10115 ")).toBe("10115");
  });
  test("rejects invalid German postal code", () => {
    expect(() => normalizePostalCode("DE", "1011")).toThrow();
  });
  test("formats NL postal codes", () => {
    expect(normalizePostalCode("NL", "1012ab")).toBe("1012 AB");
  });
  test("formats GB postal codes", () => {
    expect(normalizePostalCode("GB", "sw1a1aa")).toBe("SW1A 1AA");
  });
  test("formats SE postal codes", () => {
    expect(normalizePostalCode("SE", "11455")).toBe("114 55");
  });
  test("formats PL postal codes", () => {
    expect(normalizePostalCode("PL", "00001")).toBe("00-001");
  });
  test("formats IE postal codes", () => {
    expect(normalizePostalCode("IE", "d02x285")).toBe("D02 X285");
  });
  test("unknown country without rule passes through trimmed", () => {
    expect(normalizePostalCode("US", " 90210 ")).toBe("90210");
  });
  test("hasPostalRule", () => {
    expect(hasPostalRule("DE")).toBe(true);
    expect(hasPostalRule("US")).toBe(false);
  });
  test("rejects empty postal code", () => {
    expect(() => normalizePostalCode("DE", "  ")).toThrow();
  });
});

describe("countries", () => {
  test("countryByCode is case-insensitive", () => {
    expect(countryByCode("de")?.name).toBe("Germany");
    expect(countryByCode("GB")?.zone).toBe("non_eu");
  });
  test("unknown country returns undefined", () => {
    expect(countryByCode("US")).toBeUndefined();
  });
  test("zoneOf", () => {
    expect(zoneOf("DE")).toBe("domestic");
    expect(zoneOf("FR")).toBe("eu1");
    expect(zoneOf("ES")).toBe("eu2");
    expect(zoneOf("CH")).toBe("non_eu");
  });
  test("COUNTRIES list is sorted and frozen", () => {
    const names = COUNTRIES.map((c) => c.name);
    const sorted = [...names].sort((a, b) => a.localeCompare(b));
    expect(names).toEqual(sorted);
    expect(Object.isFrozen(COUNTRIES)).toBe(true);
  });
  test("shippableCountryCodes includes DE", () => {
    expect(shippableCountryCodes()).toContain("DE");
  });
});

describe("normalizeAddress", () => {
  const now = new Date("2026-01-01T00:00:00Z");
  test("normalizes and fingerprints", () => {
    const a = normalizeAddress({ name: "Alice", line1: "  Hauptstrasse 1 ", city: " berlin ", postalCode: "10115", country: "de" }, now);
    expect(a.country).toBe("DE");
    expect(a.city).toBe("Berlin");
    expect(a.line1).toBe("HauptStraße 1");
    expect(a.postalCode).toBe("10115");
    expect(a.fingerprint).toContain("de");
    expect(a.normalizedAt).toBe(now.toISOString());
  });
  test("rejects unsupported country", () => {
    expect(() => normalizeAddress({ name: "A", line1: "X", city: "Y", postalCode: "12345", country: "US" }, now)).toThrow(DomainError);
  });
  test("rejects invalid country code shape", () => {
    expect(() => normalizeAddress({ name: "A", line1: "X", city: "Y", postalCode: "1", country: "DEU" }, now)).toThrow();
  });
  test("rejects missing line1", () => {
    expect(() => normalizeAddress({ name: "A", line1: "  ", city: "Berlin", postalCode: "10115", country: "DE" }, now)).toThrow();
  });
  test("fingerprint is stable across case/spacing", () => {
    const a = normalizeAddress({ name: "A", line1: "Hauptstraße 1", city: "Berlin", postalCode: "10115", country: "DE" }, now);
    const b = normalizeAddress({ name: "B", line1: "HauptStraße 1", city: " berlin ", postalCode: " 10115 ", country: "de" }, now);
    expect(addressFingerprint(a)).toBe(addressFingerprint(b));
  });
});

describe("geocode", () => {
  test("stub geocoder is deterministic and caches", async () => {
    const g = new StubGeocoder(() => 1000);
    const addr = normalizeAddress({ name: "A", line1: "Hauptstraße 1", city: "Berlin", postalCode: "10115", country: "DE" });
    const r1 = await g.geocode(addr);
    const r2 = await g.geocode(addr);
    expect(r1.source).toBe("stub");
    expect(r2.source).toBe("cache");
    expect(r1.point).toEqual(r2.point);
    expect(r1.confidence).toBeGreaterThan(0);
  });
  test("haversineKm is ~0 for same point", () => {
    const p = { lat: 52.52, lon: 13.405 };
    expect(haversineKm(p, p)).toBeCloseTo(0, 5);
  });
  test("haversineKm Berlin-Paris roughly 878km", () => {
    const berlin = { lat: 52.52, lon: 13.405 };
    const paris = { lat: 48.8566, lon: 2.3522 };
    const km = haversineKm(berlin, paris);
    expect(km).toBeGreaterThan(800);
    expect(km).toBeLessThan(950);
  });
});

describe("AddressStore", () => {
  function setup() {
    const clock = new ManualClock("2026-01-01T00:00:00Z");
    const p = createPlatform(createDeps(), { clock });
    return { store: new AddressStore(p), clock };
  }
  const base = { name: "Alice", line1: "Hauptstraße 1", city: "Berlin", postalCode: "10115", country: "DE" };

  test("create dedups by fingerprint", () => {
    const { store } = setup();
    const a = store.create(base);
    const b = store.create({ ...base, name: "Alice B" });
    expect(a.id).toBe(b.id);
    expect(store.list()).toHaveLength(1);
  });
  test("get unknown throws not_found", () => {
    const { store } = setup();
    expect(() => store.get("adr_999")).toThrow(DomainError);
  });
  test("update changes fields and fingerprint", () => {
    const { store } = setup();
    const a = store.create(base);
    const u = store.update(a.id, { city: "Munich", postalCode: "80331" });
    expect(u.city).toBe("Munich");
    expect(u.postalCode).toBe("80331");
    expect(u.fingerprint).not.toBe(a.fingerprint);
  });
  test("update rejects duplicate fingerprint", () => {
    const { store } = setup();
    const a = store.create(base);
    store.create({ ...base, line1: "Other 2" });
    expect(() => store.update(a.id, { line1: "Other 2" })).toThrow(DomainError);
  });
  test("remove deletes and clears dedup index", () => {
    const { store } = setup();
    const a = store.create(base);
    store.remove(a.id);
    expect(store.list()).toHaveLength(0);
    const b = store.create(base);
    expect(b.id).not.toBe(a.id);
  });
  test("findByFingerprint", () => {
    const { store } = setup();
    const a = store.create(base);
    expect(store.findByFingerprint(a.fingerprint)?.id).toBe(a.id);
    expect(store.findByFingerprint("nope")).toBeUndefined();
  });
});