import type { CountryRates } from "./rates";

export type RateClass = "standard" | "reduced";

/** Catalog categories that count as food and get the reduced rate everywhere in the EU. */
const REDUCED_CATEGORIES = new Set(["tea", "coffee", "snacks", "pantry"]);

export function rateClassOf(category: string): RateClass {
  return REDUCED_CATEGORIES.has(category.trim().toLowerCase()) ? "reduced" : "standard";
}

export function rateFor(category: string, rates: CountryRates): number {
  return rates[rateClassOf(category)];
}
