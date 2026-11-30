const ILLUSTRATED = new Set(["tea", "coffee", "kitchen", "snacks", "ceramics", "pantry", "textiles"]);

/** Illustration for a product category; unknown categories get the generic parcel. */
export function imageFor(category: string): string {
  const key = category.trim().toLowerCase();
  return `/assets/img/${ILLUSTRATED.has(key) ? key : "generic"}.svg`;
}
