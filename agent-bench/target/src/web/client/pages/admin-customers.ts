import type { App } from "../app";
import { h } from "../core/dom";
import { formatDate, humanize } from "../core/format";
import { dataTable, statusPill } from "../components/data-table";
import { selectField } from "../components/field";
import type { Customer, PageOf } from "../types";
import { pagedList, query } from "./admin-list";

const SEGMENTS = ["new", "regular", "vip", "dormant"];

export function adminCustomers(app: App): Node {
  let q = "";
  let segment = "";
  const list = pagedList<Customer>({
    emptyTitle: "No customers match",
    load: (limit, offset) => app.api.get<PageOf<Customer>>(`/api/admin/customers?${query({ q, segment, limit, offset })}`),
    render: (rows) =>
      dataTable("Customers", [
        { header: "Name", cell: (c) => c.name },
        { header: "Email", cell: (c) => c.email },
        { header: "Segment", cell: (c) => (c.segment ? statusPill(c.segment) : "") },
        { header: "Marketing", cell: (c) => (c.marketingOptIn ? "Opted in" : "No") },
        { header: "Since", cell: (c) => formatDate(c.createdAt) },
      ], rows),
  });

  const search = h("input", { type: "search", class: "input", "aria-label": "Search customers by name or email", placeholder: "Search customers" });
  const toolbar = h(
    "form",
    { class: "toolbar", role: "search", onSubmit: (e: SubmitEvent) => (e.preventDefault(), (q = search.value.trim()), void list.reload(true)) },
    search,
    selectField({
      label: "Segment",
      name: "segment",
      options: [{ value: "", label: "All segments" }, ...SEGMENTS.map((s) => ({ value: s, label: humanize(s) }))],
      onChange: (e) => ((segment = (e.target as HTMLSelectElement).value), void list.reload(true)),
    }),
    h("button", { type: "submit", class: "btn btn--ghost" }, "Search"),
  );
  void list.reload();
  return h("div", { class: "stack" }, toolbar, list.el);
}
