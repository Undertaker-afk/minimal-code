import type { ZoneId } from "./zones";

export type CarrierId = "DHL" | "DPD" | "GLS" | "UPS";

export const CARRIERS: readonly CarrierId[] = ["DHL", "DPD", "GLS", "UPS"];

/** One bookable service. Zones missing from `transit` are not served. */
export interface ServiceDef {
  id: string;
  carrier: CarrierId;
  service: string;
  /** Business days from dispatch to delivery, `[min, max]`. */
  transit: Partial<Record<ZoneId, readonly [number, number]>>;
}

export const SERVICES: readonly ServiceDef[] = [
  { id: "dhl-standard", carrier: "DHL", service: "Paket", transit: { domestic: [1, 2], eu1: [2, 4], eu2: [3, 6], non_eu: [4, 8] } },
  { id: "dpd-classic", carrier: "DPD", service: "Classic", transit: { domestic: [1, 2], eu1: [2, 3], eu2: [3, 5] } },
  { id: "gls-business", carrier: "GLS", service: "BusinessParcel", transit: { domestic: [1, 3], eu1: [2, 4], eu2: [4, 7] } },
  { id: "ups-express", carrier: "UPS", service: "Express Saver", transit: { domestic: [1, 1], eu1: [1, 2], eu2: [1, 3], non_eu: [2, 3] } },
];

/** Each carrier offers exactly one service in this shop. */
export function serviceOfCarrier(carrier: CarrierId): ServiceDef {
  return SERVICES.find((s) => s.carrier === carrier)!;
}
