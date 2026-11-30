import type { App } from "../app";
import { h } from "../core/dom";
import { toast, toastError } from "../core/toast";
import { paths } from "../paths";
import { imageFor } from "../services/images";
import type { Product } from "../types";
import { price } from "./price";

/** Adds to cart with feedback; shared by cards and the product page. */
export async function addToCart(app: App, product: Product, qty = 1, button?: HTMLButtonElement): Promise<void> {
  if (button) button.disabled = true;
  try {
    await app.cart.add(product.sku, qty);
    app.tracker.track("add_to_cart", { sku: product.sku });
    toast(`${product.name} added to cart`, "success");
  } catch (err) {
    toastError(err, "Could not add to cart.");
  } finally {
    if (button) button.disabled = false;
  }
}

export function productCard(app: App, product: Product): HTMLElement {
  const href = paths.product(product.sku);
  const titleId = `p-${product.sku}`;
  const button = h("button", { type: "button", class: "btn btn--primary btn--small", "aria-describedby": titleId }, "Add to cart");
  button.addEventListener("click", () => void addToCart(app, product, 1, button));
  return h(
    "article",
    { class: "card product-card" },
    h("a", { href, class: "product-card__media", tabindex: -1, "aria-hidden": "true" }, h("img", { src: imageFor(product.category), alt: "", loading: "lazy", width: 320, height: 240 })),
    h(
      "div",
      { class: "product-card__body" },
      h("p", { class: "eyebrow" }, product.category),
      h("h3", { class: "product-card__title", id: titleId }, h("a", { href }, product.name)),
      h("div", { class: "product-card__foot" }, price(product.price), button),
    ),
  );
}
