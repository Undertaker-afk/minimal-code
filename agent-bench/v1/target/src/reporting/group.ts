import { bucketKey, bucketKeys } from "../analytics/buckets";
import { lineTotal } from "../discounts";
import { allocate } from "./allocate";
import { toDateRange, type ReportRange } from "./date-range";
import { emptyTotals } from "./totals";
import type { GroupBy, ReportOrder, Totals } from "./types";

export interface ReportRow extends Totals {
  key: string;
}

type Share = Omit<ReportRow, "orders"> & { orderId: string };

/** Splits an order across its categories; money is allocated by line value so parts sum exactly. */
function categoryShares(o: ReportOrder): Share[] {
  const cats = [...new Set(o.lines.map((l) => l.category))];
  const weights = cats.map((c) => o.lines.filter((l) => l.category === c).reduce((a, l) => a + lineTotal(l), 0));
  const [discounts, shipping, refunds, net] = [o.discounts, o.shipping, o.refunds, o.net].map((v) => allocate(v, weights));
  return cats.map((key, i) => ({
    key,
    orderId: o.id,
    units: o.lines.filter((l) => l.category === key).reduce((a, l) => a + l.qty, 0),
    gross: weights[i],
    discounts: discounts[i],
    shipping: shipping[i],
    refunds: refunds[i],
    net: net[i],
  }));
}

function sharesOf(o: ReportOrder, groupBy: GroupBy): Share[] {
  if (groupBy === "category") return categoryShares(o);
  const key = groupBy === "country" ? o.country : bucketKey(new Date(o.createdAt), groupBy);
  const { id, gross, discounts, shipping, refunds, net } = o;
  return [{ key, orderId: id, units: o.lines.reduce((a, l) => a + l.qty, 0), gross, discounts, shipping, refunds, net }];
}

/** Rows per group; time groupings include empty periods, other groupings are sorted by net revenue. */
export function groupOrders(orders: readonly ReportOrder[], groupBy: GroupBy, range: ReportRange): ReportRow[] {
  const rows = new Map<string, ReportRow & { ids: Set<string> }>();
  const row = (key: string) => {
    let r = rows.get(key);
    if (!r) rows.set(key, (r = { key, ...emptyTotals(), ids: new Set() }));
    return r;
  };
  const timeBased = groupBy === "day" || groupBy === "week" || groupBy === "month";
  if (timeBased) for (const key of bucketKeys(toDateRange(range), groupBy)) row(key);
  for (const o of orders) {
    for (const s of sharesOf(o, groupBy)) {
      const r = row(s.key);
      r.ids.add(s.orderId);
      r.units += s.units;
      r.gross += s.gross;
      r.discounts += s.discounts;
      r.shipping += s.shipping;
      r.refunds += s.refunds;
      r.net += s.net;
    }
  }
  const out = [...rows.values()].map(({ ids, ...r }) => ({ ...r, orders: ids.size }));
  return timeBased ? out : out.sort((a, b) => b.net - a.net || a.key.localeCompare(b.key));
}
