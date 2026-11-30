import { h } from "./dom";

const block = (cls: string) => h("div", { class: `skeleton ${cls}` });

export function skeletonCards(count = 8): HTMLElement {
  const cards = Array.from({ length: count }, () =>
    h("div", { class: "card skeleton-card" }, block("skeleton--media"), block("skeleton--line"), block("skeleton--line skeleton--short")),
  );
  return h("div", { class: "grid grid--products", "aria-hidden": "true" }, cards);
}

export function skeletonLines(count = 4): HTMLElement {
  return h(
    "div",
    { class: "stack", "aria-hidden": "true" },
    Array.from({ length: count }, (_, i) => block(i % 3 === 2 ? "skeleton--line skeleton--short" : "skeleton--line")),
  );
}

/** Generic page placeholder used by the router while a page loads. */
export function skeletonPage(): HTMLElement {
  return h(
    "div",
    { class: "page", role: "status", "aria-label": "Loading" },
    block("skeleton--title"),
    skeletonLines(3),
  );
}
