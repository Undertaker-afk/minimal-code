import { addDays, isoDay, startOfMonth, startOfWeek, type DateRange } from "../util/dates";

export type Granularity = "hour" | "day" | "week" | "month";

export function bucketStart(d: Date, g: Granularity): Date {
  switch (g) {
    case "hour":
      return new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate(), d.getUTCHours()));
    case "day":
      return new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()));
    case "week":
      return startOfWeek(d);
    case "month":
      return startOfMonth(d);
  }
}

function nextBucket(start: Date, g: Granularity): Date {
  switch (g) {
    case "hour":
      return new Date(start.getTime() + 3_600_000);
    case "day":
      return addDays(start, 1);
    case "week":
      return addDays(start, 7);
    case "month":
      return new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth() + 1, 1));
  }
}

/** Label of a bucket: `2026-01-05T09` (hour), `2026-01-05` (day, week = its Monday), `2026-01` (month). */
export function bucketKey(d: Date, g: Granularity): string {
  const start = bucketStart(d, g);
  if (g === "hour") return start.toISOString().slice(0, 13);
  if (g === "month") return isoDay(start).slice(0, 7);
  return isoDay(start);
}

/** Every bucket key touched by the range, in order, so charts get explicit zero rows. */
export function bucketKeys(range: DateRange, g: Granularity): string[] {
  const keys: string[] = [];
  for (let cur = bucketStart(range.from, g); cur < range.to; cur = nextBucket(cur, g)) keys.push(bucketKey(cur, g));
  return keys;
}

/** Aggregates items into the range's buckets; buckets without items keep their empty value. */
export function bucketize<T, A>(
  items: readonly T[],
  at: (item: T) => Date,
  range: DateRange,
  g: Granularity,
  empty: () => A,
  add: (acc: A, item: T) => void,
): { key: string; value: A }[] {
  const buckets = new Map(bucketKeys(range, g).map((k) => [k, empty()]));
  for (const item of items) {
    const acc = buckets.get(bucketKey(at(item), g));
    if (acc !== undefined) add(acc, item);
  }
  return [...buckets].map(([key, value]) => ({ key, value }));
}
