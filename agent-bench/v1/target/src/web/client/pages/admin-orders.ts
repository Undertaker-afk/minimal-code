import type { App } from "../app";
import { h } from "../core/dom";
import { formatDate, formatPrice, humanize } from "../core/format";
import { toast, toastError } from "../core/toast";
import { dataTable, statusPill } from "../components/data-table";
import { selectField } from "../components/field";
import { ORDER_STEPS } from "../components/timeline";
import { paths } from "../paths";
import type { PageOf } from "../types";
import { pagedList, query } from "./admin-list";

interface AdminOrderRow {
  id: string;
  createdAt: string;
  status: string;
  email: string;
  name: string;
  country: string;
  grandTotal: number;
  itemCount: number;
}

const STATUSES = [...ORDER_STEPS, "cancelled", "refunded"];

export function adminOrders(app: App): Node {
  let status = "";
  let q = "";

  const ship = async (row: AdminOrderRow, button: HTMLButtonElement) => {
    button.disabled = true;
    try {
      const shipment = await app.api.post<{ trackingNumber?: string }>(`/api/admin/orders/${encodeURIComponent(row.id)}/shipments`, {});
      toast(`Order ${row.id} shipped${shipment?.trackingNumber ? ` (${shipment.trackingNumber})` : ""}`, "success");
      await list.reload();
    } catch (err) {
      toastError(err);
      button.disabled = false;
    }
  };

  const list = pagedList<AdminOrderRow>({
    emptyTitle: "No orders match",
    load: (limit, offset) => app.api.get<PageOf<AdminOrderRow>>(`/api/admin/orders?${query({ status, q, limit, offset })}`),
    render: (rows) =>
      dataTable("Orders", [
        { header: "Order", cell: (o) => h("a", { href: paths.order(o.id) }, o.id) },
        { header: "Date", cell: (o) => formatDate(o.createdAt) },
        { header: "Customer", cell: (o) => h("span", { class: "stack-tight" }, o.name, h("span", { class: "muted small" }, o.email)) },
        { header: "Country", cell: (o) => o.country },
        { header: "Status", cell: (o) => statusPill(o.status) },
        { header: "Total", cell: (o) => formatPrice(o.grandTotal), numeric: true },
        {
          header: "Action",
          cell: (o) => {
            if (o.status !== "paid" && o.status !== "packed") return "";
            const b = h("button", { type: "button", class: "btn btn--ghost btn--small" }, "Ship");
            b.addEventListener("click", () => void ship(o, b));
            return b;
          },
        },
      ], rows),
  });

  const search = h("input", { type: "search", name: "q", class: "input", "aria-label": "Search orders by id, name or email", placeholder: "Search orders" });
  const toolbar = h(
    "form",
    { class: "toolbar", role: "search", onSubmit: (e: SubmitEvent) => (e.preventDefault(), (q = search.value.trim()), void list.reload(true)) },
    search,
    selectField({
      label: "Status",
      name: "status",
      options: [{ value: "", label: "All statuses" }, ...STATUSES.map((s) => ({ value: s, label: humanize(s) }))],
      onChange: (e) => ((status = (e.target as HTMLSelectElement).value), void list.reload(true)),
    }),
    h("button", { type: "submit", class: "btn btn--ghost" }, "Search"),
  );
  void list.reload();
  return h("div", { class: "stack" }, toolbar, list.el);
}
