import { requireRole } from "../http/guards";
import { csvResponse, json } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { salesReportCsv } from "./csv";
import { parseReportRange, type ReportRange } from "./date-range";
import { formatCurrency, formatPercent } from "./format";
import type { SalesReport } from "./sales-report";
import { GROUP_BY, type GroupBy } from "./types";
import type { Platform } from "../platform/platform";

function isSupportedLocale(locale: string): boolean {
  try {
    return Intl.NumberFormat.supportedLocalesOf([locale]).length > 0;
  } catch {
    return false; // malformed BCP 47 tag
  }
}

/** Human-readable headline numbers for dashboards. */
function display(report: SalesReport, locale: string) {
  const t = report.totals;
  return {
    gross: formatCurrency(t.gross, locale),
    net: formatCurrency(t.net, locale),
    aov: formatCurrency(t.orders ? Math.round(t.net / t.orders) : 0, locale),
    refundRate: formatPercent(t.gross ? t.refunds / t.gross : 0, locale),
  };
}

export function registerReportingRoutes(router: Router, p: Platform, salesReport: (range: ReportRange, groupBy: GroupBy) => SalesReport): void {
  router.get("/api/admin/reports/sales", (ctx) => {
    requireRole(ctx, "staff");
    const range = parseReportRange(ctx.query, p.clock.now());
    const groupBy = ctx.query.get("groupBy") ?? "day";
    if (!(GROUP_BY as readonly string[]).includes(groupBy)) throw DomainError.invalid(`groupBy must be one of ${GROUP_BY.join(", ")}`);
    const format = ctx.query.get("format") ?? "json";
    if (format !== "json" && format !== "csv") throw DomainError.invalid("format must be json or csv");
    const report = salesReport(range, groupBy as GroupBy);
    if (format === "csv") return csvResponse(salesReportCsv(report), `sales-${range.from}_${range.to}-${groupBy}.csv`);
    const locale = ctx.query.get("locale") ?? "de-DE";
    if (!isSupportedLocale(locale)) throw DomainError.invalid(`unsupported locale: ${locale}`);
    return json({ ...report, display: display(report, locale) });
  });
}
