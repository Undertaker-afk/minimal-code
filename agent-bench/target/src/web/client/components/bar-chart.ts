import { h, svg } from "../core/dom";

export interface Bar {
  label: string;
  value: number;
  display: string;
}

const W = 640;
const H = 200;
const PAD_BOTTOM = 22;
const GAP = 2;
const PAD_X = 18;

/**
 * Single-series column chart drawn as inline SVG. Each bar carries a <title> for hover/screen
 * readers, and a visually hidden table offers the same numbers as text.
 */
export function barChart(title: string, bars: Bar[]): HTMLElement {
  const max = Math.max(1, ...bars.map((b) => b.value));
  const slot = (W - 2 * PAD_X) / Math.max(1, bars.length);
  const width = Math.max(2, slot - GAP);
  const plotH = H - PAD_BOTTOM;
  const labelEvery = Math.ceil(bars.length / 8);

  const chart = svg(
    "svg",
    { viewBox: `0 0 ${W} ${H}`, class: "chart", role: "img", "aria-label": title },
    svg("line", { x1: PAD_X, x2: W - PAD_X, y1: plotH, y2: plotH, class: "chart__axis" }),
    bars.map((b, i) => {
      const barH = Math.max(b.value > 0 ? 2 : 0, (b.value / max) * (plotH - 8));
      const x = PAD_X + i * slot + GAP / 2;
      return svg(
        "g",
        { class: "chart__bar" },
        svg("rect", { x: PAD_X + i * slot, y: 0, width: slot, height: plotH, class: "chart__hit" }),
        svg("rect", { x, y: plotH - barH, width, height: barH, rx: Math.min(4, width / 2), class: "chart__fill" }),
        svg("title", null, `${b.label}: ${b.display}`),
        i % labelEvery === 0 ? svg("text", { x: x + width / 2, y: H - 6, class: "chart__label", "text-anchor": "middle" }, b.label) : null,
      );
    }),
  );

  return h(
    "figure",
    { class: "chart-figure" },
    h("figcaption", { class: "chart-figure__title" }, title),
    chart,
    h(
      "table",
      { class: "visually-hidden" },
      h("caption", null, title),
      h("tbody", null, bars.map((b) => h("tr", null, h("th", { scope: "row" }, b.label), h("td", null, b.display)))),
    ),
  );
}
