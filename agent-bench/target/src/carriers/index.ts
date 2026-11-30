import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { CarrierAccount, CarrierQuote, LabelPlan, LabelRequest, NormalizedTracking, PackedParcel, TrackingEvent } from "./types";
import { CARRIERS, serviceById, zoneOf } from "./carriers";
import { bracketPrice, packLines } from "./parcel";
import { normalizeStatus, trackingEvent, nextEvent, canAdvance } from "./tracking";
import { generateTrackingNumber, planLabel } from "./labels";
import { DomainError } from "../util/result";
import { array, int, object, optional, string } from "../util/schema";
import { readBody } from "../http/body";
import { json } from "../http/respond";

export type {
  CarrierId, ServiceDef, ZoneId, TrackingStatus, CarrierAccount,
  PackedParcel, CarrierQuote, LabelRequest, LabelPlan, TrackingEvent, NormalizedTracking,
} from "./types";
export { CARRIERS, SERVICES, serviceById, serviceOfCarrier, zoneOf } from "./carriers";
export { packLines, bracketPrice } from "./parcel";
export { normalizeStatus, trackingEvent, nextEvent, buildNormalized, canAdvance } from "./tracking";
export { generateTrackingNumber, planLabel } from "./labels";
export { CarrierAccountStore } from "./accounts";
export { parseRateCardCsv, lookupRate, type RateCardRow } from "./rate-cards";

interface CarrierModule {
  name: string;
  register(router: Router): void;
  quote(country: string, lines: { sku: string; qty: number }[]): CarrierQuote[];
  planLabel(req: LabelRequest, seed?: number): LabelPlan;
  normalizeStatus(raw: string): string;
}

function makeEstimate(transit: readonly [number, number]): { earliest: string; latest: string } {
  const base = Date.now() + 86_400_000;
  return {
    earliest: new Date(base + transit[0] * 86_400_000).toISOString().slice(0, 10),
    latest: new Date(base + transit[1] * 86_400_000).toISOString().slice(0, 10),
  };
}

export function createCarrierModule(_p: Platform): CarrierModule {
  const quote = (country: string, lines: { sku: string; qty: number }[]): CarrierQuote[] => {
    const zone = zoneOf(country);
    if (!zone) return [];
    const packed = packLines(lines);
    const services = [
      { id: "dhl-standard", carrier: "DHL" as const, service: "Paket", transit: { domestic: [1, 2], eu1: [2, 4], eu2: [3, 6], non_eu: [4, 8] } as const },
      { id: "dpd-classic", carrier: "DPD" as const, service: "Classic", transit: { domestic: [1, 2], eu1: [2, 3], eu2: [3, 5] } as const },
      { id: "gls-business", carrier: "GLS" as const, service: "BusinessParcel", transit: { domestic: [1, 3], eu1: [2, 4], eu2: [4, 7] } as const },
      { id: "ups-express", carrier: "UPS" as const, service: "Express Saver", transit: { domestic: [1, 1], eu1: [1, 2], eu2: [1, 3], non_eu: [2, 3] } as const },
    ];
    const rates: CarrierQuote[] = [];
    for (const s of services) {
      const t = (s.transit as Record<string, readonly [number, number]>)[zone];
      if (!t) continue;
      const price = bracketPrice(s.id, zone, packed.chargeableGrams);
      if (price === undefined) continue;
      const win = makeEstimate(t);
      rates.push({ carrier: s.carrier, service: s.service, serviceId: s.id, priceCents: price, minDays: t[0], maxDays: t[1], earliest: win.earliest, latest: win.latest });
    }
    return rates.sort((a, b) => a.priceCents - b.priceCents || a.maxDays - b.maxDays);
  };

  return {
    name: "carriers",
    quote,
    planLabel: (req, seed) => planLabel(req, seed),
    normalizeStatus: (raw) => normalizeStatus(raw),
    register(router) {
      router.get("/api/carriers", () => json({ carriers: CARRIERS }));

      router.post("/api/carrier/quotes", async (ctx) => {
        try {
          const input = await readBody(ctx, object({
            country: string(),
            lines: array(object({ sku: string(), qty: int({ min: 1 }) }), { min: 1, max: 100 }),
          }));
          const rates = quote(input.country, input.lines);
          return json({ rates });
        } catch (e) {
          if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400);
          throw e;
        }
      });

      router.post("/api/carrier/label", async (ctx) => {
        try {
          const input = await readBody(ctx, object({
            carrier: string(),
            serviceId: string(),
            destination: object({ line1: string(), city: string(), postalCode: string(), country: string() }),
            items: array(object({ sku: string(), qty: int({ min: 1 }) }), { min: 1, max: 50 }),
          }));
          const packed = packLines(input.items);
          const plan = planLabel({
            carrier: input.carrier as any,
            serviceId: input.serviceId,
            destination: input.destination,
            parcel: packed,
          });
          return json(plan);
        } catch (e) {
          if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400);
          throw e;
        }
      });

      router.post("/api/carrier/tracking/normalize", async (ctx) => {
        try {
          const input = await readBody(ctx, object({
            carrier: string(),
            trackingNumber: string(),
            events: array(object({ at: string(), rawStatus: string(), location: optional(string()) })),
          }));
          const events = input.events.map((e) => trackingEvent(e.at, e.rawStatus, e.location));
          const sorted = [...events].sort((a, b) => a.at.localeCompare(b.at));
          const last = sorted[sorted.length - 1];
          const result: NormalizedTracking = {
            carrier: input.carrier as any,
            trackingNumber: input.trackingNumber,
            status: last?.status ?? "label_created",
            events: sorted,
            lastUpdated: last?.at ?? new Date(0).toISOString(),
          };
          return json(result);
        } catch (e) {
          if (e instanceof DomainError) return json({ error: e.message, kind: e.kind }, e.status ?? 400);
          throw e;
        }
      });
    },
  };
}
