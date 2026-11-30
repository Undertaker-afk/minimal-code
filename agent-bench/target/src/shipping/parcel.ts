import { DomainError } from "../util/result";

/** Typical shipping weight and packed volume of one unit per product category. */
const UNIT_PROFILE: Record<string, { grams: number; cm3: number }> = {
  tea: { grams: 120, cm3: 450 },
  coffee: { grams: 260, cm3: 900 },
  snacks: { grams: 100, cm3: 600 },
  pantry: { grams: 350, cm3: 1000 },
  kitchen: { grams: 600, cm3: 4000 },
};
const DEFAULT_PROFILE = { grams: 400, cm3: 1500 };

export interface Box {
  name: string;
  dims: readonly [number, number, number];
  tareGrams: number;
}

/** Available cartons, smallest first. */
export const BOXES: readonly Box[] = [
  { name: "S", dims: [25, 17, 10], tareGrams: 150 },
  { name: "M", dims: [35, 25, 15], tareGrams: 280 },
  { name: "L", dims: [50, 35, 25], tareGrams: 520 },
  { name: "XL", dims: [60, 40, 40], tareGrams: 800 },
];

/** Carriers' hard limit per parcel. */
export const MAX_PARCEL_GRAMS = 31_500;
/** Share of a carton's volume usable for goods once padding is added. */
const FILL_RATIO = 0.8;
/** Volumetric weight: cm³ / 5000 = kg, i.e. cm³ / 5 = grams. */
const CM3_PER_GRAM = 5;

export interface PackedBox {
  box: string;
  grossGrams: number;
  volumetricGrams: number;
  /** What carriers bill: the larger of gross and volumetric weight. */
  chargeableGrams: number;
}

export interface Parcel {
  boxes: PackedBox[];
  weightGrams: number;
}

const volume = (b: Box) => b.dims[0] * b.dims[1] * b.dims[2];
const capacity = (b: Box) => volume(b) * FILL_RATIO;

function packed(box: Box, goodsGrams: number): PackedBox {
  const grossGrams = goodsGrams + box.tareGrams;
  const volumetricGrams = Math.round(volume(box) / CM3_PER_GRAM);
  return { box: box.name, grossGrams, volumetricGrams, chargeableGrams: Math.max(grossGrams, volumetricGrams) };
}

/** Packs order lines into the smallest carton that fits, or splits evenly over XL cartons. */
export function packLines(lines: readonly { category: string; qty: number }[]): Parcel {
  if (lines.length === 0) throw DomainError.invalid("cannot pack an empty order");
  let grams = 0;
  let cm3 = 0;
  for (const l of lines) {
    const unit = UNIT_PROFILE[l.category] ?? DEFAULT_PROFILE;
    grams += unit.grams * l.qty;
    cm3 += unit.cm3 * l.qty;
  }
  const single = BOXES.find((b) => capacity(b) >= cm3 && grams + b.tareGrams <= MAX_PARCEL_GRAMS);
  let boxes: PackedBox[];
  if (single) {
    boxes = [packed(single, grams)];
  } else {
    const xl = BOXES[BOXES.length - 1];
    const count = Math.max(Math.ceil(cm3 / capacity(xl)), Math.ceil(grams / (MAX_PARCEL_GRAMS - xl.tareGrams)));
    const share = Math.ceil(grams / count);
    boxes = Array.from({ length: count }, () => packed(xl, share));
  }
  return { boxes, weightGrams: boxes.reduce((a, b) => a + b.grossGrams, 0) };
}
