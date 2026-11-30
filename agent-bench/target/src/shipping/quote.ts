import type { Cents } from "../money";
import { sortBy } from "../util/collections";
import type { CarrierId } from "./carriers";
import { SERVICES } from "./carriers";
import { estimateDelivery } from "./delivery-estimate";
import { packLines } from "./parcel";
import { parcelPrice } from "./rate-table";
import { zoneOf } from "./zones";

export interface ShippingLine {
  sku: string;
  category: string;
  qty: number;
  unitPrice: Cents;
}

export interface ShippingInput {
  country: string;
  lines: ShippingLine[];
}

export interface ShippingRate {
  id: string;
  carrier: CarrierId;
  service: string;
  price: Cents;
  minDays: number;
  maxDays: number;
  earliest: string;
  latest: string;
}

/** All services that can deliver this order, cheapest first. Unknown countries get no rates. */
export function quoteRates(input: ShippingInput, now: Date): ShippingRate[] {
  const zone = zoneOf(input.country);
  if (!zone || input.lines.length === 0) return [];
  const parcel = packLines(input.lines);
  const rates: ShippingRate[] = [];
  for (const s of SERVICES) {
    const transit = s.transit[zone];
    const price = transit && parcelPrice(s.id, zone, parcel);
    if (!transit || price === undefined) continue;
    const window = estimateDelivery(now, transit);
    rates.push({ id: s.id, carrier: s.carrier, service: s.service, price, minDays: transit[0], maxDays: transit[1], ...window });
  }
  return sortBy(rates, (r) => r.price, (r) => r.maxDays);
}
