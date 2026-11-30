import { h, type Child } from "../core/dom";

export interface Column<T> {
  header: string;
  cell(row: T): Child;
  numeric?: boolean;
}

/** Accessible table wrapped in a horizontally scrollable region for narrow screens. */
export function dataTable<T>(caption: string, columns: Column<T>[], rows: T[]): HTMLElement {
  return h(
    "div",
    { class: "table-wrap", role: "region", "aria-label": caption, tabindex: 0 },
    h(
      "table",
      { class: "table" },
      h("caption", { class: "visually-hidden" }, caption),
      h("thead", null, h("tr", null, columns.map((c) => h("th", { scope: "col", class: c.numeric ? "num" : undefined }, c.header)))),
      h("tbody", null, rows.map((row) => h("tr", null, columns.map((c) => h("td", { class: c.numeric ? "num" : undefined }, c.cell(row)))))),
    ),
  );
}

export function statusPill(status: string): HTMLElement {
  return h("span", { class: `pill pill--${status.replace(/[^a-z_]/gi, "")}` }, status.replace(/_/g, " "));
}
