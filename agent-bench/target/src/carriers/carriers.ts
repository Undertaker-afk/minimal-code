import type { CarrierId, ServiceDef, ZoneId } from "./types";

export const CARRIERS: readonly CarrierId[] = ["DHL", "DPD", "GLS", "UPS"];

export const SERVICES: readonly ServiceDef[] = [
  { id: "dhl-standard", carrier: "DHL", service: "Paket", transit: { domestic: [1, 2], eu1: [2, 4], eu2: [3, 6], non_eu: [4, 8] } },
  { id: "dpd-classic", carrier: "DPD", service: "Classic", transit: { domestic: [1, 2], eu1: [2, 3], eu2: [3, 5] } },
  { id: "gls-business", carrier: "GLS", service: "BusinessParcel", transit: { domestic: [1, 3], eu1: [2, 4], eu2: [4, 7] } },
  { id: "ups-express", carrier: "UPS", service: "Express Saver", transit: { domestic: [1, 1], eu1: [1, 2], eu2: [1, 3], non_eu: [2, 3] } },
];

export function serviceById(id: string): ServiceDef | undefined {
  return SERVICES.find((s) => s.id === id);
}

export function serviceOfCarrier(carrier: CarrierId): ServiceDef {
  const s = SERVICES.find((x) => x.carrier === carrier);
  if (!s) throw new Error(`unknown carrier: ${carrier}`);
  return s;
}

export function zoneOf(country: string): ZoneId | undefined {
  const zones: Record<string, ZoneId> = {
    DE: "domestic",
    AT: "eu1", BE: "eu1", CZ: "eu1", DK: "eu1", FR: "eu1", LU: "eu1", NL: "eu1", PL: "eu1",
    BG: "eu2", CY: "eu2", EE: "eu2", ES: "eu2", FI: "eu2", GR: "eu2", HR: "eu2", HU: "eu2",
    IE: "eu2", IT: "eu2", LT: "eu2", LV: "eu2", MT: "eu2", PT: "eu2", RO: "eu2", SE: "eu2",
    SI: "eu2", SK: "eu2",
    CH: "non_eu", GB: "non_eu", NO: "non_eu",
  };
  return zones[country.trim().toUpperCase()];
}