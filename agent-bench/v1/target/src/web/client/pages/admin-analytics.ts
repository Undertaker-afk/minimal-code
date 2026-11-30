import type { App } from "../app";
import { h, mount } from "../core/dom";
import { formatPercent, formatPrice, humanize } from "../core/format";
import { skeletonLines } from "../core/skeleton";
import { toastError } from "../core/toast";
import { barChart } from "../components/bar-chart";
import { dataTable } from "../components/data-table";
import { selectField } from "../components/field";
import { statTiles } from "../components/stat-tiles";
import { emptyState, errorState } from "../components/states";
import { saveBlob } from "../services/download";
import { query } from "./admin-list";

interface Summary {
  range: { from: string; to: string };
  orders: number;
  revenue: number;
  aov: number;
  conversionRate: number;
  funnel: { step: string; sessions: number; rate: number }[];
  topProducts: { sku: string; name: string; views: number; units: number; revenue: number }[];
  daily: { day: string; orders: number; revenue: number; sessions: number }[];
}

const isoDay = (d: Date) => d.toISOString().slice(0, 10);

function rangeFor(days: number, now = new Date()): { from: string; to: string } {
  const from = new Date(now.getTime() - (days - 1) * 86_400_000);
  return { from: isoDay(from), to: isoDay(now) };
}

function funnel(steps: Summary["funnel"]): HTMLElement {
  return h(
    "ol",
    { class: "funnel" },
    steps.map((s) =>
      h(
        "li",
        { class: "funnel__step" },
        h("span", { class: "funnel__label" }, humanize(s.step)),
        h("meter", { class: "funnel__meter", min: 0, max: 1, value: s.rate, "aria-label": `${humanize(s.step)} rate` }),
        h("span", { class: "funnel__value" }, `${s.sessions} · ${formatPercent(s.rate)}`),
      ),
    ),
  );
}

function summaryView(s: Summary): Node {
  return h(
    "div",
    { class: "stack" },
    statTiles([
      { label: "Revenue", value: formatPrice(s.revenue) },
      { label: "Orders", value: String(s.orders) },
      { label: "Average order", value: formatPrice(s.aov) },
      { label: "Conversion", value: formatPercent(s.conversionRate) },
    ]),
    h("section", { class: "card pad" }, barChart("Daily revenue", s.daily.map((d) => ({ label: d.day.slice(5), value: d.revenue, display: formatPrice(d.revenue) })))),
    h(
      "div",
      { class: "two-col" },
      h("section", { class: "card pad stack" }, h("h2", null, "Funnel"), s.funnel.length ? funnel(s.funnel) : h("p", { class: "muted" }, "No sessions yet.")),
      h(
        "section",
        { class: "card pad stack" },
        h("h2", null, "Top products"),
        s.topProducts.length
          ? dataTable("Top products", [
              { header: "Product", cell: (p) => p.name },
              { header: "Views", cell: (p) => p.views, numeric: true },
              { header: "Units", cell: (p) => p.units, numeric: true },
              { header: "Revenue", cell: (p) => formatPrice(p.revenue), numeric: true },
            ], s.topProducts)
          : h("p", { class: "muted" }, "No sales in this range."),
      ),
    ),
  );
}

export function adminAnalytics(app: App): Node {
  let days = 30;
  const body = h("div", null);

  const load = async () => {
    mount(body, skeletonLines(6));
    try {
      const s = await app.api.get<Summary>(`/api/admin/analytics/summary?${query(rangeFor(days))}`);
      mount(body, s.orders || s.funnel.length ? summaryView(s) : emptyState("No activity in this range"));
    } catch (err) {
      mount(body, errorState(err, () => void load()));
    }
  };

  const download = async (button: HTMLButtonElement) => {
    button.disabled = true;
    try {
      const range = rangeFor(days);
      const blob = await app.api.blob(`/api/admin/reports/sales?${query({ ...range, groupBy: "day", format: "csv" })}`);
      saveBlob(blob, `sales-${range.from}-${range.to}.csv`);
    } catch (err) {
      toastError(err, "Report download failed.");
    } finally {
      button.disabled = false;
    }
  };

  const csv = h("button", { type: "button", class: "btn btn--ghost" }, "Download sales CSV");
  csv.addEventListener("click", () => void download(csv));
  const toolbar = h(
    "div",
    { class: "toolbar" },
    selectField({
      label: "Range",
      name: "range",
      value: String(days),
      options: [7, 30, 90].map((d) => ({ value: String(d), label: `Last ${d} days` })),
      onChange: (e) => ((days = Number((e.target as HTMLSelectElement).value)), void load()),
    }),
    csv,
  );
  void load();
  return h("div", { class: "stack" }, toolbar, body);
}
