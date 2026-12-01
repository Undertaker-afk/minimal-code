import { h } from "../core/dom";
import { formatPrice } from "../core/format";

export function price(cents: number, opts: { compareAt?: number; large?: boolean } = {}): HTMLElement {
  return h(
    "span",
    { class: opts.large ? "price price--large" : "price" },
    opts.compareAt && opts.compareAt > cents
      ? [h("del", { class: "price__was" }, h("span", { class: "visually-hidden" }, "was "), formatPrice(opts.compareAt)), " "]
      : null,
    h("data", { value: (cents / 100).toFixed(2) }, formatPrice(cents)),
  );
}

/** Label/amount row for order summaries. */
export function amountRow(label: string, cents: number | string, opts: { negative?: boolean; strong?: boolean } = {}): HTMLElement {
  const value = typeof cents === "string" ? cents : `${opts.negative && cents > 0 ? "−" : ""}${formatPrice(cents)}`;
  return h("div", { class: opts.strong ? "amount-row amount-row--total" : "amount-row" }, h("dt", null, label), h("dd", null, value));
}
