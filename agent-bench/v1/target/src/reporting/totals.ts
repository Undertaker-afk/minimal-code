import type { ReportOrder, Totals } from "./types";

export const emptyTotals = (): Totals => ({ orders: 0, units: 0, gross: 0, discounts: 0, shipping: 0, refunds: 0, net: 0 });

export function computeTotals(orders: readonly ReportOrder[]): Totals {
  const t = emptyTotals();
  for (const o of orders) {
    t.orders++;
    t.units += o.lines.reduce((a, l) => a + l.qty, 0);
    t.gross += o.gross;
    t.discounts += o.discounts;
    t.shipping += o.shipping;
    t.refunds += o.refunds;
    t.net += o.net;
  }
  return t;
}
