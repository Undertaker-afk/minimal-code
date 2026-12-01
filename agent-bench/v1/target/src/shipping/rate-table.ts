import type { Cents } from "../money";
import type { Parcel } from "./parcel";
import type { ZoneId } from "./zones";

/** Upper bounds (inclusive, chargeable grams) of the weight brackets. */
export const WEIGHT_BRACKETS = [2_000, 5_000, 10_000, 31_500] as const;

/** Net price list per service and zone, one price per weight bracket. */
const PRICES: Record<string, Partial<Record<ZoneId, readonly Cents[]>>> = {
  "dhl-standard": {
    domestic: [499, 599, 799, 1699],
    eu1: [1399, 1699, 2299, 3699],
    eu2: [1599, 1999, 2699, 4499],
    non_eu: [2899, 3499, 4499, 6999],
  },
  "dpd-classic": {
    domestic: [459, 559, 749, 1499],
    eu1: [1290, 1590, 2190, 3490],
    eu2: [1490, 1890, 2590, 4290],
  },
  "gls-business": {
    domestic: [429, 529, 699, 1399],
    eu1: [1190, 1490, 1990, 3290],
    eu2: [1390, 1790, 2390, 3990],
  },
  "ups-express": {
    domestic: [1290, 1590, 1990, 3490],
    eu1: [2490, 2990, 3790, 5990],
    eu2: [2990, 3490, 4490, 6990],
    non_eu: [3990, 4790, 5990, 8990],
  },
};

/** Price of one parcel, or undefined if the service does not serve the zone or the weight. */
export function bracketPrice(serviceId: string, zone: ZoneId, chargeableGrams: number): Cents | undefined {
  const row = PRICES[serviceId]?.[zone];
  const i = WEIGHT_BRACKETS.findIndex((max) => chargeableGrams <= max);
  return row && i >= 0 ? row[i] : undefined;
}

/** Each carton of a multi-box shipment is billed as its own parcel. */
export function parcelPrice(serviceId: string, zone: ZoneId, parcel: Parcel): Cents | undefined {
  let total = 0;
  for (const box of parcel.boxes) {
    const price = bracketPrice(serviceId, zone, box.chargeableGrams);
    if (price === undefined) return undefined;
    total += price;
  }
  return total;
}
