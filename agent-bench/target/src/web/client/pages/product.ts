import type { PageContext } from "../app";
import { h } from "../core/dom";
import { humanize } from "../core/format";
import { price } from "../components/price";
import { addToCart, productCard } from "../components/product-card";
import { qtyStepper } from "../components/qty-stepper";
import { emptyState, errorState } from "../components/states";
import { isApiError } from "../core/api";
import { productInfo } from "../services/catalog";
import { imageFor } from "../services/images";
import type { Product } from "../types";

export async function productPage({ app, params, signal }: PageContext): Promise<Node> {
  let product: Product;
  try {
    product = await app.api.get<Product>(`/products/${encodeURIComponent(params.sku)}`, signal);
  } catch (err) {
    if (isApiError(err, 404)) return emptyState("Product not found", "It may have been removed from the catalog.", h("a", { href: "/shop", class: "btn btn--ghost" }, "Back to shop"));
    return errorState(err, () => app.nav.reload());
  }
  const info = await productInfo(app.api, product.sku, signal);
  app.tracker.track("product_view", { sku: product.sku });

  const soldOut = info ? !info.inStock : false;
  let qty = 1;
  const add = h("button", { type: "button", class: "btn btn--primary btn--block", disabled: soldOut }, soldOut ? "Sold out" : "Add to cart");
  add.addEventListener("click", () => void addToCart(app, product, qty, add));

  const stockNote = info && (info.inStock ? (info.stock <= 5 ? `Only ${info.stock} left` : "In stock") : "Currently out of stock");
  const related = app.flags.enabled("recommendations") && info?.related.length ? info.related.slice(0, 4) : [];

  return h(
    "article",
    { class: "page product" },
    h("nav", { class: "breadcrumbs", "aria-label": "Breadcrumb" }, h("a", { href: "/shop" }, "Shop"), " / ", h("a", { href: `/shop?category=${encodeURIComponent(product.category)}` }, humanize(product.category))),
    h(
      "div",
      { class: "product__layout" },
      h("div", { class: "product__media card" }, h("img", { src: imageFor(product.category), alt: "", width: 640, height: 480 })),
      h(
        "div",
        { class: "product__info stack" },
        h("p", { class: "eyebrow" }, product.category),
        h("h1", null, product.name),
        price(product.price, { large: true }),
        h("p", { class: "muted small" }, "Price includes VAT."),
        info?.description && h("p", { class: "product__description" }, info.description),
        stockNote && h("p", { class: soldOut ? "stock stock--out" : "stock" }, stockNote),
        product.tags.length > 0 && h("ul", { class: "chips", "aria-label": "Tags" }, product.tags.map((t) => h("li", { class: "chip chip--static" }, t))),
        h("div", { class: "product__buy" }, qtyStepper({ value: 1, label: "Quantity", max: info?.stock || 99, onChange: (n) => void (qty = n) }), add),
      ),
    ),
    related.length > 0 && h("section", { class: "related", "aria-labelledby": "related-title" }, h("h2", { id: "related-title" }, "You may also like"), h("div", { class: "grid grid--products" }, related.map((p) => productCard(app, p)))),
  );
}
