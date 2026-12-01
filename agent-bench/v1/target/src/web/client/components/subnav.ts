import { h } from "../core/dom";

/** Secondary navigation (account sections, admin sections). Links are handled by the router. */
export function subnav(label: string, items: { href: string; label: string }[], current: string): HTMLElement {
  return h(
    "nav",
    { class: "subnav", "aria-label": label },
    items.map((i) => h("a", { href: i.href, class: "subnav__link", "aria-current": i.href === current ? "page" : undefined }, i.label)),
  );
}
