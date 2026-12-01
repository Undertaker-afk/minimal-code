import { addDays, daysBetween, isoDay, parseIsoDay, startOfDay, type DateRange } from "../util/dates";
import { DomainError } from "../util/result";

export const PRESETS = ["last7", "last30", "mtd", "ytd"] as const;
export type Preset = (typeof PRESETS)[number];
export const MAX_SPAN_DAYS = 366;

/** Inclusive calendar-day range (UTC). */
export interface ReportRange {
  from: string;
  to: string;
}

export function presetRange(preset: Preset, now: Date): ReportRange {
  const today = startOfDay(now);
  const from = {
    last7: () => addDays(today, -6),
    last30: () => addDays(today, -29),
    mtd: () => new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), 1)),
    ytd: () => new Date(Date.UTC(today.getUTCFullYear(), 0, 1)),
  }[preset]();
  return { from: isoDay(from), to: isoDay(today) };
}

function day(value: string, name: string): Date {
  try {
    return parseIsoDay(value);
  } catch {
    throw DomainError.invalid(`${name} must be a date (YYYY-MM-DD)`);
  }
}

/** Reads `preset` or `from`+`to` from the query; defaults to `last30`. */
export function parseReportRange(query: URLSearchParams, now: Date): ReportRange {
  const preset = query.get("preset");
  const from = query.get("from");
  const to = query.get("to");
  if (preset && (from || to)) throw DomainError.invalid("use either preset or from/to, not both");
  if (preset) {
    if (!(PRESETS as readonly string[]).includes(preset)) throw DomainError.invalid(`preset must be one of ${PRESETS.join(", ")}`);
    return presetRange(preset as Preset, now);
  }
  if (!from && !to) return presetRange("last30", now);
  if (!from || !to) throw DomainError.invalid("from and to must be given together");
  const span = daysBetween(day(from, "from"), day(to, "to"));
  if (span < 0) throw DomainError.invalid("from must not be after to");
  if (span >= MAX_SPAN_DAYS) throw DomainError.invalid(`range must not exceed ${MAX_SPAN_DAYS} days`);
  return { from, to };
}

/** Half-open instant range covering the inclusive days. */
export function toDateRange(r: ReportRange): DateRange {
  return { from: parseIsoDay(r.from), to: addDays(parseIsoDay(r.to), 1) };
}
