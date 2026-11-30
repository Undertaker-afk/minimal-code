import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { normalizeAddress, addressFingerprint } from "./normalize";
import { COUNTRIES, countryByCode } from "./countries";
import { DomainError } from "../util/result";
import { int, object, optional, string } from "../util/schema";
import { readBody } from "../http/body";
import { json } from "../http/respond";
import { StubGeocoder, haversineKm, type GeoPoint, type GeoResult } from "./geocode";
import { AddressStore, type StoredAddress } from "./store";
import type { AddressInput, NormalizedAddress } from "./types";

export type { AddressInput, NormalizedAddress, Country, ZoneId } from "./types";
export type { StoredAddress } from "./store";
export { normalizeAddress, addressFingerprint } from "./normalize";
export { normalizePostalCode, hasPostalRule } from "./postal-codes";
export { COUNTRIES, countryByCode, zoneOf, shippableCountryCodes } from "./countries";
export { StubGeocoder, haversineKm, type GeoPoint, type GeoResult } from "./geocode";
export { AddressStore } from "./store";

const addressSchema = object({
  name: string({ min: 1, max: 200 }),
  line1: string({ min: 1, max: 200 }),
  line2: optional(string({ max: 200 })),
  city: string({ min: 1, max: 100 }),
  postalCode: string({ min: 1, max: 16 }),
  country: string({ min: 2, max: 2 }),
});

export interface AddressModule {
  name: string;
  store: AddressStore;
  normalize(input: AddressInput): NormalizedAddress;
  geocode(addr: NormalizedAddress): Promise<GeoResult>;
  distance(a: GeoPoint, b: GeoPoint): number;
  register(router: Router): void;
}

export function createAddressModule(p: Platform): AddressModule {
  const geocoder = new StubGeocoder(() => p.clock.now().getTime());
  const store = new AddressStore(p);
  return {
    name: "addresses",
    store,
    normalize: (input) => normalizeAddress(input, p.clock.now()),
    geocode: (addr) => geocoder.geocode(addr),
    distance: haversineKm,
    register(router) {
      registerAddressRoutes(router, geocoder, store, p);
    },
  };
}

export function registerAddressRoutes(router: Router, geocoder: StubGeocoder, store: AddressStore, p: Platform): void {
  router.post("/api/addresses/normalize", async (ctx) => {
    try {
      const input = await readBody(ctx, addressSchema);
      const normalized = normalizeAddress(input, p.clock.now());
      return json(normalized);
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });

  router.post("/api/addresses", async (ctx) => {
    try {
      const input = await readBody(ctx, addressSchema);
      return json(store.create(input), 201);
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });

  router.get("/api/addresses/countries", () => json(COUNTRIES));
  router.get("/api/addresses/countries/:code", (ctx) => {
    const c = countryByCode(ctx.params.code);
    if (!c) throw DomainError.notFound("country", ctx.params.code);
    return json(c);
  });
  router.get("/api/addresses", () => json(store.list()));
  router.get("/api/addresses/:id", (ctx) => json(store.get(ctx.params.id)));
  router.put("/api/addresses/:id", async (ctx) => {
    try {
      const input = await readBody(ctx, object({
        name: optional(string({ min: 1, max: 200 })),
        line1: optional(string({ min: 1, max: 200 })),
        line2: optional(string({ max: 200 })),
        city: optional(string({ min: 1, max: 100 })),
        postalCode: optional(string({ min: 1, max: 16 })),
        country: optional(string({ min: 2, max: 2 })),
      }));
      return json(store.update(ctx.params.id, input as Partial<AddressInput>));
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });
  router.delete("/api/addresses/:id", (ctx) => { store.remove(ctx.params.id); return json({ ok: true }); });

  router.post("/api/addresses/geocode", async (ctx) => {
    try {
      const input = await readBody(ctx, addressSchema);
      const normalized = normalizeAddress(input, p.clock.now());
      const geo = await geocoder.geocode(normalized);
      return json({ address: normalized, geo });
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });

  router.post("/api/addresses/distance", async (ctx) => {
    try {
      const body = await readBody(ctx, object({
        from: object({ lat: int({ min: -90, max: 90 }), lon: int({ min: -180, max: 180 }) }),
        to: object({ lat: int({ min: -90, max: 90 }), lon: int({ min: -180, max: 180 }) }),
      }));
      return json({ km: haversineKm({ lat: body.from.lat, lon: body.from.lon }, { lat: body.to.lat, lon: body.to.lon }) });
    } catch (e) {
      if (e instanceof DomainError) return json({ error: e.message, kind: e.kind, issues: e.issues }, e.status ?? 400);
      throw e;
    }
  });
}