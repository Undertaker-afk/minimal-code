import type { App, PageContext } from "../app";
import { h, mount } from "../core/dom";
import { formatPrice } from "../core/format";
import { skeletonLines } from "../core/skeleton";
import { toastError } from "../core/toast";
import { amountRow } from "../components/price";
import { promoBox } from "../components/promo-box";
import { qtyStepper } from "../components/qty-stepper";
import { emptyState, errorState } from "../components/states";
import { paths } from "../paths";
import { productBySku } from "../services/catalog";
import { imageFor } from "../services/images";
import type { ServerCart, ServerCartLine } from "../types";

function lineRow(app: App, line: ServerCartLine, name: string, refresh: () => void): HTMLElement {
  const change = async (qty: number) => {
    try {
      await app.cart.setQty(line.sku, qty);
      refresh();
    } catch (err) {
      toastError(err, "Could not update the cart.");
      throw err;
    }
  };
  return h(
    "li",
    { class: "cart-line" },
    h("img", { src: imageFor(line.category), alt: "", width: 72, height: 54, class: "cart-line__img" }),
    h("div", { class: "cart-line__info" }, h("a", { href: paths.product(line.sku) }, name), h("p", { class: "muted small" }, `${formatPrice(line.unitPrice)} each`)),
    qtyStepper({ value: line.qty, label: `Quantity of ${name}`, onChange: change }),
    h("p", { class: "cart-line__total" }, formatPrice(line.unitPrice * line.qty)),
    h("button", { type: "button", class: "btn btn--text", "aria-label": `Remove ${name}`, onClick: () => void change(0).catch(() => undefined) }, "Remove"),
  );
}

export function cartSummary(cart: ServerCart, cta?: Node): HTMLElement {
  return h(
    "div",
    { class: "summary card" },
    h("h2", { class: "summary__title" }, "Summary"),
    h("dl", { class: "amounts" }, amountRow("Subtotal", cart.totals.subtotal), cart.totals.discount > 0 && amountRow("Discount", cart.totals.discount, { negative: true }), amountRow("Total", cart.totals.total, { strong: true })),
    h("p", { class: "muted small" }, "Shipping and VAT breakdown are calculated at checkout."),
    cta,
  );
}

export function cartPage({ app }: PageContext): Node {
  const root = h("div", { class: "cart__body" }, skeletonLines(4));

  const refresh = async () => {
    try {
      const cart = await app.cart.load();
      if (!cart || !cart.items.length) {
        mount(root, emptyState("Your cart is empty", "Find something you like in the shop.", h("a", { href: "/shop", class: "btn btn--ghost" }, "Browse products")));
        return;
      }
      const names = await Promise.all(cart.items.map((l) => productBySku(app.api, l.sku).then((p) => p?.name ?? l.sku)));
      const focusedLabel = document.activeElement?.getAttribute("aria-label");
      mount(
        root,
        h(
          "div",
          { class: "cart__layout" },
          h("ul", { class: "cart-lines", "aria-label": "Items in your cart" }, cart.items.map((l, i) => lineRow(app, l, names[i], () => void refresh()))),
          h("div", { class: "stack" }, promoBox(app, () => void refresh()), cartSummary(cart, h("a", { href: "/checkout", class: "btn btn--primary btn--block" }, "Checkout"))),
        ),
      );
      // Re-rendering replaces the controls; keep keyboard users where they were.
      if (focusedLabel) root.querySelector<HTMLElement>(`:is(button, input)[aria-label="${CSS.escape(focusedLabel)}"]`)?.focus();
    } catch (err) {
      mount(root, errorState(err, () => void refresh()));
    }
  };

  void refresh();
  return h("section", { class: "page cart" }, h("h1", null, "Cart"), root);
}
