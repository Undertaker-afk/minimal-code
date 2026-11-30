import type { Catalog } from "../catalog";
import type { Cents } from "../money";
import type { AnalyticsEvent } from "./types";

export interface ProductStats {
  sku: string;
  name: string;
  views: number;
  units: number;
  revenue: Cents;
}

/** Products ranked by revenue, then units, then views. */
export function topProducts(events: readonly AnalyticsEvent[], catalog: Catalog, limit = 10): ProductStats[] {
  const stats = new Map<string, ProductStats>();
  const entry = (sku: string) => {
    let s = stats.get(sku);
    if (!s) stats.set(sku, (s = { sku, name: catalog.get(sku)?.name ?? sku, views: 0, units: 0, revenue: 0 }));
    return s;
  };
  for (const e of events) {
    if (e.type === "product_view" && e.sku) entry(e.sku).views++;
    if (e.type === "purchase") {
      for (const line of e.lines ?? []) {
        const s = entry(line.sku);
        s.units += line.qty;
        s.revenue += line.revenue;
      }
    }
  }
  return [...stats.values()]
    .sort((a, b) => b.revenue - a.revenue || b.units - a.units || b.views - a.views || a.sku.localeCompare(b.sku))
    .slice(0, limit);
}
