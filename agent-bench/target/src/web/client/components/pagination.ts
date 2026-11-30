import { h } from "../core/dom";

/** Windowed page list: first, last and two neighbours, with gaps as null. */
export function pageWindow(page: number, pageCount: number): (number | null)[] {
  const pages = new Set([1, pageCount, page - 1, page, page + 1].filter((p) => p >= 1 && p <= pageCount));
  const sorted = [...pages].sort((a, b) => a - b);
  const out: (number | null)[] = [];
  sorted.forEach((p, i) => {
    if (i > 0 && p - sorted[i - 1] > 1) out.push(null);
    out.push(p);
  });
  return out;
}

export function pagination(page: number, pageCount: number, onPage: (page: number) => void): HTMLElement | null {
  if (pageCount <= 1) return null;
  const button = (p: number, label: string, aria?: string) =>
    h("button", { type: "button", class: "page-btn", "aria-label": aria, disabled: p < 1 || p > pageCount, onClick: () => onPage(p) }, label);
  return h(
    "nav",
    { class: "pagination", "aria-label": "Pagination" },
    button(page - 1, "Previous", "Previous page"),
    pageWindow(page, pageCount).map((p) =>
      p === null
        ? h("span", { class: "page-gap", "aria-hidden": "true" }, "…")
        : h("button", { type: "button", class: "page-btn", "aria-current": p === page ? "page" : undefined, "aria-label": `Page ${p}`, onClick: () => onPage(p) }, String(p)),
    ),
    button(page + 1, "Next", "Next page"),
  );
}
