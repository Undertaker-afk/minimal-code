import type { App } from "../app";
import { h } from "../core/dom";
import { formatDate, formatPrice } from "../core/format";
import { dataTable, statusPill } from "../components/data-table";
import { emptyState } from "../components/states";
import { paths } from "../paths";
import type { OrderSummaryRow } from "../types";

export async function ordersSection(app: App, signal: AbortSignal): Promise<Node> {
  const orders = await app.api.get<OrderSummaryRow[]>("/api/account/orders", signal);
  if (!orders.length) return emptyState("No orders yet", "Orders you place while signed in appear here.", h("a", { href: "/shop", class: "btn btn--ghost" }, "Start shopping"));
  return h(
    "div",
    { class: "stack" },
    h("h2", null, "Order history"),
    dataTable("Your orders", [
      { header: "Order", cell: (o) => h("a", { href: paths.order(o.id) }, o.id) },
      { header: "Date", cell: (o) => formatDate(o.createdAt) },
      { header: "Status", cell: (o) => statusPill(o.status) },
      { header: "Items", cell: (o) => o.itemCount, numeric: true },
      { header: "Total", cell: (o) => formatPrice(o.grandTotal), numeric: true },
    ], orders),
  );
}
