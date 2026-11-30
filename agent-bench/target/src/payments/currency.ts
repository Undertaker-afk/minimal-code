import type { Cents } from "../money";
import { DomainError } from "../util/result";

const formatters = new Map<string, Intl.NumberFormat>();

/** Formats minor units for display, e.g. (1999, "EUR", "de-DE") -> "19,99 €". */
export function formatMinor(amount: Cents, currency = "EUR", locale = "en-IE"): string {
  const key = `${locale}|${currency}`;
  let f = formatters.get(key);
  if (!f) formatters.set(key, (f = new Intl.NumberFormat(locale, { style: "currency", currency })));
  return f.format(amount / 100);
}

/** Validates a positive integer amount of cents. */
export function positiveAmount(value: number, what = "amount"): Cents {
  if (!Number.isInteger(value) || value <= 0) throw DomainError.invalid(`${what} must be a positive integer number of cents`);
  return value;
}
