import { toDecimal } from "./format";
import type { SalesReport } from "./sales-report";

const COLUMNS = ["key", "orders", "units", "gross", "discounts", "shipping", "refunds", "net"] as const;

function cell(value: string | number): string {
  const s = String(value);
  return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}

/** Group labels are free text: they get a leading quote when they look like a formula, so spreadsheets don't evaluate them. */
const label = (s: string) => cell(/^[=+\-@]/.test(s) ? `'${s}` : s);

/** Sales report as CSV with amounts in EUR decimals and a trailing TOTAL row. */
export function salesReportCsv(report: SalesReport): string {
  const lines = [COLUMNS.join(",")];
  for (const r of [...report.rows, { key: "TOTAL", ...report.totals }]) {
    lines.push(
      [label(r.key), r.orders, r.units, toDecimal(r.gross), toDecimal(r.discounts), toDecimal(r.shipping), toDecimal(r.refunds), toDecimal(r.net)]
        .join(","),
    );
  }
  return `${lines.join("\r\n")}\r\n`;
}
