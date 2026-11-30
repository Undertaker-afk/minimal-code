import type { Catalog } from "../catalog";
import type { Cents } from "../money";
import { addDays, isoDay, parseIsoDay, type DateRange } from "../util/dates";
import { bucketize } from "./buckets";
import type { EventStore } from "./event-store";
import { funnel, type FunnelStep } from "./funnel";
import { buildSessions } from "./sessions";
import { topProducts, type ProductStats } from "./top-products";

export interface AnalyticsSummary {
  range: { from: string; to: string };
  orders: number;
  revenue: Cents;
  aov: Cents;
  conversionRate: number;
  funnel: FunnelStep[];
  topProducts: ProductStats[];
  daily: { day: string; orders: number; revenue: Cents; sessions: number }[];
}

/** `from`/`to` are inclusive calendar days (UTC). */
export function summarize(store: EventStore, catalog: Catalog, from: string, to: string): AnalyticsSummary {
  const range: DateRange = { from: parseIsoDay(from), to: addDays(parseIsoDay(to), 1) };
  const events = store.query({ from: range.from, to: range.to });
  const purchases = events.filter((e) => e.type === "purchase");
  // Visits made only of server-side purchases (no client tracking) are not browsing sessions.
  const sessions = buildSessions(events).filter((s) => s.events.some((e) => e.type !== "purchase"));
  const converted = sessions.filter((s) => s.events.some((e) => e.type === "purchase")).length;
  const revenue = purchases.reduce((a, e) => a + (e.revenue ?? 0), 0);

  const daily = bucketize(
    [...purchases.map((e) => ({ at: new Date(e.at), revenue: e.revenue ?? 0, session: false })), ...sessions.map((s) => ({ at: s.start, revenue: 0, session: true }))],
    (x) => x.at,
    range,
    "day",
    () => ({ orders: 0, revenue: 0, sessions: 0 }),
    (acc, x) => {
      if (x.session) acc.sessions++;
      else {
        acc.orders++;
        acc.revenue += x.revenue;
      }
    },
  ).map(({ key, value }) => ({ day: key, ...value }));

  return {
    range: { from: isoDay(range.from), to },
    orders: purchases.length,
    revenue,
    aov: purchases.length ? Math.round(revenue / purchases.length) : 0,
    conversionRate: sessions.length ? converted / sessions.length : 0,
    funnel: funnel(sessions),
    topProducts: topProducts(events, catalog),
    daily,
  };
}
