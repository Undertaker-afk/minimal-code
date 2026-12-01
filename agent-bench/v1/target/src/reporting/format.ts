import type { Cents } from "../money";

const currencyFormats = new Map<string, Intl.NumberFormat>();

/** Locale-aware EUR amount, e.g. 123456 -> "1.234,56 €" (de-DE) or "€1,234.56" (en-US). */
export function formatCurrency(cents: Cents, locale = "de-DE"): string {
  let f = currencyFormats.get(locale);
  if (!f) currencyFormats.set(locale, (f = new Intl.NumberFormat(locale, { style: "currency", currency: "EUR" })));
  return f.format(cents / 100);
}

/** Ratio as a percentage, e.g. 0.125 -> "12,5 %" (de-DE). */
export function formatPercent(ratio: number, locale = "de-DE", digits = 1): string {
  return new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: digits }).format(ratio);
}

/** Machine-readable decimal for exports: 1234 -> "12.34", -5 -> "-0.05". */
export function toDecimal(cents: Cents): string {
  const sign = cents < 0 ? "-" : "";
  const abs = Math.abs(cents);
  return `${sign}${Math.floor(abs / 100)}.${String(abs % 100).padStart(2, "0")}`;
}
