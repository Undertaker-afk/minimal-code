import type { Order } from "../orders";
import type { ReportRange } from "./date-range";
import { groupOrders, type ReportRow } from "./group";
import { collectOrders } from "./source";
import { computeTotals } from "./totals";
import type { GroupBy, ReportingPorts, Totals } from "./types";

export interface SalesReport {
  range: ReportRange;
  groupBy: GroupBy;
  rows: ReportRow[];
  totals: Totals;
}

export function buildSalesReport(orders: readonly Order[], ports: ReportingPorts, range: ReportRange, groupBy: GroupBy): SalesReport {
  const included = collectOrders(orders, ports, range);
  return { range, groupBy, rows: groupOrders(included, groupBy, range), totals: computeTotals(included) };
}
