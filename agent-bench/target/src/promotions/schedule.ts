import type { Schedule } from "./types";

/** True when `now` falls inside every constraint of the schedule (all in UTC). */
export function isWithinSchedule(s: Schedule | undefined, now: Date): boolean {
  if (!s) return true;
  const t = now.getTime();
  if (s.startsAt && t < new Date(s.startsAt).getTime()) return false;
  if (s.endsAt && t >= new Date(s.endsAt).getTime()) return false;
  if (s.weekdays && s.weekdays.length > 0 && !s.weekdays.includes(now.getUTCDay())) return false;
  if (s.hours) {
    const h = now.getUTCHours();
    const { from, to } = s.hours;
    // Windows like 22–2 wrap around midnight.
    const inside = from <= to ? h >= from && h < to : h >= from || h < to;
    if (!inside) return false;
  }
  return true;
}

/** True once the schedule can never match again. */
export function hasEnded(s: Schedule | undefined, now: Date): boolean {
  return !!s?.endsAt && now.getTime() >= new Date(s.endsAt).getTime();
}
