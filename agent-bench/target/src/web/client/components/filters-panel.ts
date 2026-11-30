import { h, formValues } from "../core/dom";
import { humanize, parseEuros } from "../core/format";
import type { CatalogQuery, SortKey } from "../services/catalog-query";
import type { Facet } from "../services/catalog";
import { field, selectField } from "./field";

const SORT_LABELS: Record<SortKey, string> = {
  relevance: "Featured",
  price_asc: "Price: low to high",
  price_desc: "Price: high to low",
  name: "Name",
};

const euros = (cents?: number) => (cents === undefined ? "" : String(cents / 100));

/** Catalog filters. Emits a partial query; the page owns URL state. */
export function filtersPanel(q: CatalogQuery, categories: string[], facets: Facet[] | undefined, onApply: (patch: Partial<CatalogQuery>) => void): HTMLElement {
  const counts = new Map(facets?.map((f) => [f.value, f.count]));
  const categoryOptions = [{ value: "", label: "All categories" }, ...categories.map((c) => ({ value: c, label: counts.has(c) ? `${humanize(c)} (${counts.get(c)})` : humanize(c) }))];

  const form = h(
    "form",
    {
      class: "filters",
      "aria-label": "Filter products",
      onSubmit: (e: SubmitEvent) => {
        e.preventDefault();
        const v = formValues(form);
        onApply({ q: v.q, category: v.category || undefined, minPrice: parseEuros(v.min), maxPrice: parseEuros(v.max), sort: v.sort as SortKey, page: 1 });
      },
      onChange: (e: Event) => {
        if ((e.target as HTMLElement).tagName === "SELECT") form.requestSubmit();
      },
    },
    field({ label: "Search", name: "q", type: "search", value: q.q }),
    selectField({ label: "Category", name: "category", value: q.category ?? "", options: categoryOptions }),
    h(
      "div",
      { class: "field-row" },
      field({ label: "Min €", name: "min", inputmode: "decimal", value: euros(q.minPrice) }),
      field({ label: "Max €", name: "max", inputmode: "decimal", value: euros(q.maxPrice) }),
    ),
    selectField({ label: "Sort by", name: "sort", value: q.sort, options: Object.entries(SORT_LABELS).map(([value, label]) => ({ value, label })) }),
    h(
      "div",
      { class: "filters__actions" },
      h("button", { type: "submit", class: "btn btn--ghost" }, "Apply"),
      h("button", { type: "button", class: "btn btn--text", onClick: () => onApply({ q: "", category: undefined, minPrice: undefined, maxPrice: undefined, sort: "relevance", page: 1 }) }, "Reset"),
    ),
  );
  return form;
}
