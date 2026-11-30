/** Date helpers. All calendar math is done in UTC. */
export const MS_PER_DAY = 86_400_000;

/** `YYYY-MM-DD` of a date in UTC. */
export function isoDay(d: Date): string {
  return d.toISOString().slice(0, 10);
}

export function parseIsoDay(day: string): Date {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(day)) throw new Error(`invalid day: ${day}`);
  const d = new Date(`${day}T00:00:00Z`);
  if (Number.isNaN(d.getTime()) || isoDay(d) !== day) throw new Error(`invalid day: ${day}`);
  return d;
}

export function startOfDay(d: Date): Date {
  return new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()));
}

export function addDays(d: Date, days: number): Date {
  return new Date(d.getTime() + days * MS_PER_DAY);
}

/** Monday of the ISO week containing `d`. */
export function startOfWeek(d: Date): Date {
  const day = startOfDay(d);
  const dow = (day.getUTCDay() + 6) % 7; // 0 = Monday
  return addDays(day, -dow);
}

export function startOfMonth(d: Date): Date {
  return new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), 1));
}

export function isWeekend(d: Date): boolean {
  const dow = d.getUTCDay();
  return dow === 0 || dow === 6;
}

/** Adds business days (Mon–Fri), skipping the given holidays (`YYYY-MM-DD`). */
export function addBusinessDays(d: Date, days: number, holidays: ReadonlySet<string> = new Set()): Date {
  let cur = startOfDay(d);
  let left = days;
  while (left > 0) {
    cur = addDays(cur, 1);
    if (!isWeekend(cur) && !holidays.has(isoDay(cur))) left--;
  }
  return cur;
}

/** Whole days between two dates (b - a), ignoring time of day. */
export function daysBetween(a: Date, b: Date): number {
  return Math.round((startOfDay(b).getTime() - startOfDay(a).getTime()) / MS_PER_DAY);
}

export interface DateRange {
  from: Date; // inclusive
  to: Date; // exclusive
}

export function inRange(d: Date, r: DateRange): boolean {
  const t = d.getTime();
  return t >= r.from.getTime() && t < r.to.getTime();
}
