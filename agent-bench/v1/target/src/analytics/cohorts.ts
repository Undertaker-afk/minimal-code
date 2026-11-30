import { isoDay, startOfWeek } from "../util/dates";
import type { AnalyticsEvent } from "./types";

export interface Cohort {
  /** Monday of the week of the customers' first purchase. */
  cohort: string;
  size: number;
  /** retention[i] = share of the cohort that purchased in week i after the cohort week (i = 0 is always 1). */
  retention: number[];
}

const WEEK_MS = 7 * 86_400_000;

const customerKey = (e: AnalyticsEvent) => e.customerId ?? e.email;

/** Weekly cohorts by first purchase over the last `weeks` weeks up to `now`. */
export function weeklyCohorts(purchases: readonly AnalyticsEvent[], weeks: number, now: Date): Cohort[] {
  const currentWeek = startOfWeek(now).getTime();
  const firstWeek = currentWeek - (weeks - 1) * WEEK_MS;
  const activeWeeks = new Map<string, Set<number>>();
  for (const e of purchases) {
    const key = customerKey(e);
    if (!key) continue;
    let set = activeWeeks.get(key);
    if (!set) activeWeeks.set(key, (set = new Set()));
    set.add(startOfWeek(new Date(e.at)).getTime());
  }
  const cohorts = new Map<number, Set<number>[]>();
  for (const set of activeWeeks.values()) {
    const first = Math.min(...set);
    if (first < firstWeek || first > currentWeek) continue;
    const list = cohorts.get(first) ?? [];
    list.push(set);
    cohorts.set(first, list);
  }
  const out: Cohort[] = [];
  for (let week = firstWeek; week <= currentWeek; week += WEEK_MS) {
    const members = cohorts.get(week) ?? [];
    const span = Math.round((currentWeek - week) / WEEK_MS) + 1;
    const retention = Array.from({ length: span }, (_, i) =>
      members.length ? members.filter((s) => s.has(week + i * WEEK_MS)).length / members.length : 0,
    );
    out.push({ cohort: isoDay(new Date(week)), size: members.length, retention });
  }
  return out;
}
