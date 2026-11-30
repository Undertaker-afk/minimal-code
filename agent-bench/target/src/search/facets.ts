import type { Product } from "../csv";
import type { Cents } from "../money";

export interface FacetValue {
  value: string;
  count: number;
}

export interface PriceBucket {
  label: string;
  min: Cents;
  /** Exclusive upper bound; absent for the open-ended top bucket. */
  max?: Cents;
  count: number;
}

export interface Facets {
  categories: FacetValue[];
  tags: FacetValue[];
  price: PriceBucket[];
}

const BUCKETS: Omit<PriceBucket, "count">[] = [
  { label: "under €5", min: 0, max: 500 },
  { label: "€5 – €20", min: 500, max: 2000 },
  { label: "€20 – €50", min: 2000, max: 5000 },
  { label: "€50 and up", min: 5000 },
];

function counts(values: string[]): FacetValue[] {
  const m = new Map<string, number>();
  for (const v of values) m.set(v, (m.get(v) ?? 0) + 1);
  return [...m].map(([value, count]) => ({ value, count })).sort((a, b) => b.count - a.count || a.value.localeCompare(b.value));
}

export function computeFacets(products: Product[]): Facets {
  return {
    categories: counts(products.map((p) => p.category)),
    tags: counts(products.flatMap((p) => p.tags)),
    price: BUCKETS.map((b) => ({ ...b, count: products.filter((p) => p.price >= b.min && (b.max === undefined || p.price < b.max)).length })),
  };
}
