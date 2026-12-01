import { DomainError } from "../util/result";
import type { PackedParcel } from "./types";

const UNIT_PROFILE: Record<string, { grams: number; cm3: number }> = {
  tea: { grams: 120, cm3: 450 },
  coffee: { grams: 260, cm3: 900 },
  snacks: { grams: 100, cm3: 600 },
  pantry: { grams: 350, cm3: 1000 },
  kitchen: { grams: 600, cm3: 4000 },
};
const DEFAULT = { grams: 400, cm3: 1500 };

const BOXES = [
  { name: "S", cap: 25 * 17 * 10, tare: 150 },
  { name: "M", cap: 35 * 25 * 15, tare: 280 },
  { name: "L", cap: 50 * 35 * 25, tare: 520 },
  { name: "XL", cap: 60 * 40 * 40, tare: 800 },
] as const;
const MAX = 31_500;

export function packLines(lines: ReadonlyArray<{ sku: string; qty: number }>): PackedParcel {
  if (lines.length === 0) throw DomainError.invalid("cannot pack an empty order");
  let grams = 0;
  let cm3 = 0;
  for (const l of lines) {
    const p = UNIT_PROFILE[l.sku] ?? DEFAULT;
    grams += p.grams * l.qty;
    cm3 += p.cm3 * l.qty;
  }
  const single = BOXES.find((b) => b.cap >= cm3 && grams + b.tare <= MAX);
  if (single) {
    const gross = grams + single.tare;
    return {
      boxes: [{ name: single.name, grossGrams: gross, chargeableGrams: Math.max(cm3, gross) }],
      weightGrams: gross,
      chargeableGrams: Math.max(cm3, gross),
    };
  }
  const xl = BOXES[3];
  const count = Math.max(Math.ceil(cm3 / xl.cap), Math.ceil(grams / (MAX - xl.tare)));
  const shareG = Math.ceil(grams / count);
  const shareV = Math.ceil(cm3 / count);
  const boxes = Array.from({ length: count }, () => {
    const gross = shareG + xl.tare;
    return { name: xl.name, grossGrams: gross, chargeableGrams: Math.max(shareV, gross) };
  });
  return {
    boxes,
    weightGrams: boxes.reduce((a, b) => a + b.grossGrams, 0),
    chargeableGrams: boxes.reduce((a, b) => a + b.chargeableGrams, 0),
  };
}

const BRACKETS = [2_000, 5_000, 10_000, 31_500] as const;
const PRICES: Record<string, Record<string, readonly number[]>> = {
  "dhl-standard": { domestic: [499, 599, 799, 1699], eu1: [1399, 1699, 2299, 3699], eu2: [1599, 1999, 2699, 4499], non_eu: [2899, 3499, 4499, 6999] },
  "dpd-classic": { domestic: [459, 559, 749, 1499], eu1: [1290, 1590, 2190, 3490], eu2: [1490, 1890, 2590, 4290] },
  "gls-business": { domestic: [429, 529, 699, 1399], eu1: [1190, 1490, 1990, 3290], eu2: [1390, 1790, 2390, 3990] },
  "ups-express": { domestic: [1290, 1590, 1990, 3490], eu1: [2490, 2990, 3790, 5990], eu2: [2990, 3490, 4490, 6990], non_eu: [3990, 4790, 5990, 8990] },
};

export function bracketPrice(serviceId: string, zone: string, chargeableGrams: number): number | undefined {
  const row = PRICES[serviceId]?.[zone];
  const i = BRACKETS.findIndex((m) => chargeableGrams <= m);
  return row && i >= 0 ? row[i] : undefined;
}