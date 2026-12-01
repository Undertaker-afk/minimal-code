import { DomainError } from "../util/result";
import type { CarrierId, LabelPlan, LabelRequest } from "./types";
import { serviceById } from "./carriers";
import { bracketPrice } from "./parcel";

const FORMATS: Record<CarrierId, { prefix: string; digits: number; format: "pdf" | "zpl" }> = {
  DHL: { prefix: "JD", digits: 12, format: "pdf" },
  DPD: { prefix: "0", digits: 13, format: "zpl" },
  GLS: { prefix: "GLS", digits: 10, format: "pdf" },
  UPS: { prefix: "1Z", digits: 16, format: "zpl" },
};

function zoneFor(country: string): string | undefined {
  const zones: Record<string, string> = {
    DE: "domestic", AT: "eu1", BE: "eu1", CZ: "eu1", DK: "eu1", FR: "eu1", LU: "eu1", NL: "eu1", PL: "eu1",
    BG: "eu2", CY: "eu2", EE: "eu2", ES: "eu2", FI: "eu2", GR: "eu2", HR: "eu2", HU: "eu2",
    IE: "eu2", IT: "eu2", LT: "eu2", LV: "eu2", MT: "eu2", PT: "eu2", RO: "eu2", SE: "eu2", SI: "eu2", SK: "eu2",
    CH: "non_eu", GB: "non_eu", NO: "non_eu",
  };
  return zones[country.trim().toUpperCase()];
}

export function generateTrackingNumber(carrier: CarrierId, seed: number): string {
  const f = FORMATS[carrier];
  const n = String(Math.abs(seed) % 10 ** f.digits).padStart(f.digits, "0");
  return `${f.prefix}${n}`;
}

export function planLabel(req: LabelRequest, seed = Date.now()): LabelPlan {
  const svc = serviceById(req.serviceId);
  if (!svc) throw DomainError.invalid(`unknown service: ${req.serviceId}`);
  if (svc.carrier !== req.carrier) throw DomainError.invalid(`service ${req.serviceId} not for ${req.carrier}`);
  const zone = zoneFor(req.destination.country);
  if (!zone) throw DomainError.invalid(`unsupported destination: ${req.destination.country}`);
  const transit = svc.transit[zone as keyof typeof svc.transit];
  if (!transit) throw DomainError.invalid(`${req.carrier} does not serve ${req.destination.country}`);
  const price = bracketPrice(req.serviceId, zone, req.parcel.chargeableGrams);
  if (price === undefined) throw DomainError.invalid("parcel exceeds weight limits");
  const f = FORMATS[req.carrier];
  return {
    carrier: req.carrier,
    serviceId: req.serviceId,
    trackingNumber: generateTrackingNumber(req.carrier, seed),
    labelFormat: f.format,
    estimatedCostCents: price,
  };
}