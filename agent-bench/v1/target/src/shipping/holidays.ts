import { memoize } from "../util/memo";

/** Fixed-date public holidays on which carriers do not deliver (month-day). */
const FIXED_HOLIDAYS = ["01-01", "05-01", "10-03", "12-24", "12-25", "12-26", "12-31"];

const holidaysOfYear = memoize((year: number): string[] => FIXED_HOLIDAYS.map((md) => `${year}-${md}`));

/** Holidays (`YYYY-MM-DD`) of the given year and the following one, enough for any delivery window. */
export function holidaysAround(d: Date): ReadonlySet<string> {
  const year = d.getUTCFullYear();
  return new Set([...holidaysOfYear(year), ...holidaysOfYear(year + 1)]);
}
