import type { Cents } from "../money";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { computeBreakdown, type TaxBreakdown, type TaxLineInput } from "./breakdown";
import { rateFor } from "./categories";
import { EU_RATES, ratesFor, type CountryRates } from "./rates";
import { registerTaxRoutes } from "./routes";

export type { TaxBreakdown, TaxLineInput } from "./breakdown";
export type { CountryRates } from "./rates";
export type { LineTotals } from "./line-totals";
export { calcLineTotals } from "./line-totals";
export { parseVatId, isReverseCharge } from "./reverse-charge";

export interface TaxRates {
  all(): readonly CountryRates[];
  forCountry(country: string): CountryRates | undefined;
  /** Rate in percent for a category in a country, or undefined outside the EU. */
  rateFor(category: string, country: string): number | undefined;
}

export interface TaxModule {
  rates: TaxRates;
  breakdown(lines: readonly TaxLineInput[], country: string, discount: Cents, opts?: { vatId?: string }): TaxBreakdown;
  register(router: Router): void;
}

export function createTaxModule(p: Platform): TaxModule {
  const rates: TaxRates = {
    all: () => EU_RATES,
    forCountry: ratesFor,
    rateFor: (category, country) => {
      const r = ratesFor(country);
      return r && rateFor(category, r);
    },
  };
  const module: TaxModule = {
    rates,
    breakdown: (lines, country, discount, opts = {}) =>
      computeBreakdown(lines, country, discount, { homeCountry: p.config.homeCountry, vatId: opts.vatId }),
    register: (router) => registerTaxRoutes(router, module),
  };
  return module;
}
