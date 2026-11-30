import { h } from "../core/dom";

export interface Stat {
  label: string;
  value: string;
  hint?: string;
}

export function statTiles(stats: Stat[]): HTMLElement {
  return h(
    "dl",
    { class: "stats" },
    stats.map((s) => h("div", { class: "stat" }, h("dt", { class: "stat__label" }, s.label), h("dd", { class: "stat__value" }, s.value), s.hint && h("dd", { class: "stat__hint" }, s.hint))),
  );
}
