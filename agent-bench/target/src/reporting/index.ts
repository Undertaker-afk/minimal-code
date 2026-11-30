import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { ReportRange } from "./date-range";
import { registerReportingRoutes } from "./routes";
import { buildSalesReport, type SalesReport } from "./sales-report";
import type { GroupBy, ReportingPorts } from "./types";

export type { GroupBy, OrderMeta, RefundRecord, ReportingPorts, Totals } from "./types";
export type { ReportRange } from "./date-range";
export type { SalesReport } from "./sales-report";
export { computeTotals } from "./totals";
export { formatCurrency, formatPercent } from "./format";

export interface ReportingModule {
  salesReport(range: ReportRange, groupBy: GroupBy): SalesReport;
  register(router: Router): void;
}

export function createReportingModule(p: Platform, ports: ReportingPorts): ReportingModule {
  const salesReport = (range: ReportRange, groupBy: GroupBy) => buildSalesReport(p.deps.orders.all(), ports, range, groupBy);
  return { salesReport, register: (router) => registerReportingRoutes(router, p, salesReport) };
}
