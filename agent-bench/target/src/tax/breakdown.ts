import type { Cents } from "../money";
import { DomainError } from "../util/result";
import { rateFor } from "./categories";
import { calcLineTotals, type LineTotals } from "./line-totals";
import { ratesFor } from "./rates";
import { isReverseCharge } from "./reverse-charge";

export interface TaxLineInput {
  category: string;
  unitPrice: Cents;
  qty: number;
}

export interface TaxBreakdown {
  net: Cents;
  vat: Cents;
  gross: Cents;
  /** One entry per input line, same order. `rate` is in percent (19 = 19 %). */
  lines: LineTotals[];
  reverseCharge: boolean;
}

export interface BreakdownOptions {
  homeCountry: string;
  vatId?: string;
}

/**
 * VAT breakdown for VAT-inclusive prices shipped to `country`.
 * - EU consumers pay the destination country's rates (OSS).
 * - EU businesses with a valid VAT id outside the home country pay net (reverse charge).
 * - Destinations outside the EU are zero-rated exports, priced net of home-country VAT.
 */
export function computeBreakdown(lines: readonly TaxLineInput[], country: string, discount: Cents, opts: BreakdownOptions): TaxBreakdown {
  if (!/^[A-Za-z]{2}$/.test(country)) throw DomainError.invalid(`invalid country code: ${country}`);
  const dest = ratesFor(country);
  const home = ratesFor(opts.homeCountry);
  if (!home) throw new Error(`home country ${opts.homeCountry} has no VAT rates`);
  const reverseCharge = isReverseCharge(opts.vatId, country, opts.homeCountry);
  const zeroRated = reverseCharge || !dest;
  const basis = (zeroRated ? undefined : dest) ?? home;
  const totals = calcLineTotals(
    lines.map((l) => ({ unitPrice: l.unitPrice, qty: l.qty, rate: rateFor(l.category, basis) })),
    discount,
    zeroRated,
  );
  const sum = (k: "net" | "vat" | "gross") => totals.reduce((a, t) => a + t[k], 0);
  return { net: sum("net"), vat: sum("vat"), gross: sum("gross"), lines: totals, reverseCharge };
}
