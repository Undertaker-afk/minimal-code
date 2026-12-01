import type { App, PageContext } from "../app";
import { isApiError } from "../core/api";
import { h } from "../core/dom";
import { formatDate, formatDateTime, formatPrice, humanize } from "../core/format";
import { formatAddress } from "../components/address-form";
import { amountRow } from "../components/price";
import { emptyState, errorState } from "../components/states";
import { statusSteps, timeline, type TimelineEntry } from "../components/timeline";
import { paths } from "../paths";
import { productBySku } from "../services/catalog";
import type { Order, OrderDetails, ServerCartLine } from "../types";

async function linesList(app: App, lines: ServerCartLine[]): Promise<HTMLElement> {
  const names = await Promise.all(lines.map((l) => productBySku(app.api, l.sku).then((p) => p?.name ?? l.sku)));
  return h(
    "ul",
    { class: "order-lines" },
    lines.map((l, i) => h("li", { class: "order-line" }, h("a", { href: paths.product(l.sku) }, names[i]), h("span", { class: "muted" }, `× ${l.qty}`), h("span", null, formatPrice(l.unitPrice * l.qty)))),
  );
}

function history(d: OrderDetails): TimelineEntry[] {
  const entries: TimelineEntry[] = [{ at: d.order.createdAt, title: "Order placed" }];
  for (const step of d.history) entries.push({ at: step.at, title: humanize(step.to) });
  for (const ev of d.shipment?.events ?? []) entries.push({ at: ev.at, title: ev.description || humanize(ev.status), detail: ev.location });
  return entries;
}

function detailsView(d: OrderDetails, lines: HTMLElement): HTMLElement {
  return h(
    "div",
    { class: "order__layout" },
    h(
      "div",
      { class: "stack" },
      statusSteps(d.status),
      d.shipment &&
        h(
          "section",
          { class: "card pad", "aria-labelledby": "ship-title" },
          h("h2", { id: "ship-title" }, "Delivery"),
          h("p", null, `${d.shipment.carrier} · tracking `, h("code", null, d.shipment.trackingNumber)),
          h("p", { class: "muted" }, `Estimated ${formatDate(d.shipment.estimate.earliest)} – ${formatDate(d.shipment.estimate.latest)}`),
        ),
      h("section", { class: "card pad", "aria-labelledby": "items-title" }, h("h2", { id: "items-title" }, "Items"), lines),
      h("section", { class: "card pad", "aria-labelledby": "hist-title" }, h("h2", { id: "hist-title" }, "History"), timeline(history(d))),
    ),
    h(
      "aside",
      { class: "stack" },
      h(
        "section",
        { class: "summary card" },
        h("h2", { class: "summary__title" }, "Total"),
        h(
          "dl",
          { class: "amounts" },
          amountRow("Subtotal", d.order.totals.subtotal),
          d.order.totals.discount > 0 && amountRow("Discount", d.order.totals.discount, { negative: true }),
          amountRow(`Shipping (${d.shipping.carrier} ${d.shipping.service})`, d.shipping.free ? "Free" : formatPrice(d.shipping.price)),
          amountRow("Incl. VAT", d.tax.vat),
          amountRow("Total", d.grandTotal, { strong: true }),
        ),
        d.payment && h("p", { class: "muted small" }, `Payment: ${humanize(d.payment.method)}, ${humanize(d.payment.status).toLowerCase()}`),
      ),
      h("section", { class: "card pad" }, h("h2", null, "Ship to"), formatAddress({ name: d.name, ...d.address }), h("p", { class: "muted small" }, d.email)),
    ),
  );
}

export async function orderPage({ app, params, signal }: PageContext): Promise<Node> {
  const id = encodeURIComponent(params.id);
  try {
    const details = await app.api.get<OrderDetails>(`/api/orders/${id}/details`, signal).catch(async (err) => {
      if (!isApiError(err, 404) && !isApiError(err, 0)) throw err;
      return { order: await app.api.get<Order>(`/orders/${id}`, signal) } as Pick<OrderDetails, "order">;
    });
    const lines = await linesList(app, details.order.lines);
    const head = h("header", { class: "page__head" }, h("h1", null, `Order ${details.order.id}`), h("p", { class: "muted" }, `Placed ${formatDateTime(details.order.createdAt)}`));
    if (!("status" in details)) {
      const t = details.order.totals;
      return h("section", { class: "page" }, head, h("section", { class: "card pad stack" }, lines, h("dl", { class: "amounts" }, amountRow("Subtotal", t.subtotal), t.discount > 0 && amountRow("Discount", t.discount, { negative: true }), amountRow("Total", t.total, { strong: true }))));
    }
    return h("section", { class: "page order" }, head, detailsView(details, lines));
  } catch (err) {
    if (isApiError(err, 404)) return emptyState("Order not found", "Check the link from your confirmation email.", h("a", { href: "/shop", class: "btn btn--ghost" }, "Back to shop"));
    return errorState(err, () => app.nav.reload());
  }
}
