import { describe, expect, test } from "bun:test";
import { allocate } from "../../src/reporting/allocate";
import { salesReportCsv } from "../../src/reporting/csv";
import { parseReportRange, presetRange } from "../../src/reporting/date-range";
import { formatCurrency, formatPercent, toDecimal } from "../../src/reporting/format";
import { computeTotals } from "../../src/reporting/totals";
import type { ReportOrder } from "../../src/reporting/types";

const now = new Date("2026-03-15T10:00:00Z");
const q = (s: string) => new URLSearchParams(s);

describe("date ranges", () => {
  test("presets", () => {
    expect(presetRange("last7", now)).toEqual({ from: "2026-03-09", to: "2026-03-15" });
    expect(presetRange("last30", now)).toEqual({ from: "2026-02-14", to: "2026-03-15" });
    expect(presetRange("mtd", now)).toEqual({ from: "2026-03-01", to: "2026-03-15" });
    expect(presetRange("ytd", now)).toEqual({ from: "2026-01-01", to: "2026-03-15" });
  });

  test("explicit range and default", () => {
    expect(parseReportRange(q("from=2026-01-01&to=2026-01-31"), now)).toEqual({ from: "2026-01-01", to: "2026-01-31" });
    expect(parseReportRange(q(""), now)).toEqual(presetRange("last30", now));
  });

  test("rejects invalid ranges", () => {
    expect(() => parseReportRange(q("preset=last90"), now)).toThrow(/preset must be/);
    expect(() => parseReportRange(q("preset=mtd&from=2026-01-01"), now)).toThrow(/either/);
    expect(() => parseReportRange(q("from=2026-01-01"), now)).toThrow(/together/);
    expect(() => parseReportRange(q("from=2026-02-30&to=2026-03-01"), now)).toThrow(/YYYY-MM-DD/);
    expect(() => parseReportRange(q("from=2026-03-02&to=2026-03-01"), now)).toThrow(/after/);
    expect(() => parseReportRange(q("from=2024-01-01&to=2026-01-01"), now)).toThrow(/exceed/);
  });
});

describe("money helpers", () => {
  test("formatCurrency uses Intl with de-DE by default", () => {
    expect(formatCurrency(123456)).toBe("1.234,56 €");
    expect(formatCurrency(123456, "en-US")).toBe("€1,234.56");
  });

  test("formatPercent and toDecimal", () => {
    expect(formatPercent(0.125, "en-US")).toBe("12.5%");
    expect(toDecimal(1234)).toBe("12.34");
    expect(toDecimal(-5)).toBe("-0.05");
  });

  test("allocate keeps the sum exact", () => {
    expect(allocate(100, [1, 1, 1])).toEqual([34, 33, 33]);
    expect(allocate(7, [0, 0])).toEqual([4, 3]);
    expect(allocate(999, [3000, 1000]).reduce((a, b) => a + b)).toBe(999);
  });
});

const row = (o: Partial<ReportOrder>): ReportOrder => ({
  id: "o", createdAt: "2026-03-01T00:00:00Z", status: "paid", country: "DE",
  lines: [{ sku: "A", category: "tea", unitPrice: 500, qty: 2 }],
  gross: 1000, discounts: 100, shipping: 490, refunds: 0, net: 1390, ...o,
});

describe("totals and csv", () => {
  test("computeTotals sums every column", () => {
    expect(computeTotals([row({}), row({ refunds: 390, net: 1000 })])).toEqual({
      orders: 2, units: 4, gross: 2000, discounts: 200, shipping: 980, refunds: 390, net: 2390,
    });
  });

  test("csv escapes labels and appends a total row", () => {
    const totals = computeTotals([row({})]);
    const csv = salesReportCsv({
      range: { from: "2026-03-01", to: "2026-03-01" },
      groupBy: "category",
      rows: [{ key: 'Tea, "loose"', ...totals }, { key: "=cmd", ...totals }],
      totals,
    });
    expect(csv.split("\r\n")).toEqual([
      "key,orders,units,gross,discounts,shipping,refunds,net",
      '"Tea, ""loose""",1,2,10.00,1.00,4.90,0.00,13.90',
      "'=cmd,1,2,10.00,1.00,4.90,0.00,13.90",
      "TOTAL,1,2,10.00,1.00,4.90,0.00,13.90",
      "",
    ]);
  });
});
