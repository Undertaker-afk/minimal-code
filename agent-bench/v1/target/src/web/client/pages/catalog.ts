import type { PageContext } from "../app";
import { h, mount } from "../core/dom";
import { humanize, plural } from "../core/format";
import { skeletonCards } from "../core/skeleton";
import { filtersPanel } from "../components/filters-panel";
import { pagination } from "../components/pagination";
import { productCard } from "../components/product-card";
import { emptyState, errorState } from "../components/states";
import { loadCatalog, type CatalogView } from "../services/catalog";
import { catalogSearch, parseCatalogQuery, type CatalogQuery } from "../services/catalog-query";

/** Product listing. Filter state lives in the URL; results re-render in place without moving focus. */
export async function catalogPage({ app, query, signal }: PageContext): Promise<Node> {
  let q = parseCatalogQuery(query);
  let view: CatalogView;
  try {
    view = await loadCatalog(app.api, q, signal);
  } catch (err) {
    return h("section", { class: "page" }, h("h1", null, "Shop"), errorState(err, () => app.nav.reload()));
  }

  const heading = h("h1", null);
  const summary = h("p", { class: "muted", role: "status", "aria-live": "polite" });
  const results = h("div", { class: "catalog__results" });
  const aside = h("aside", { class: "catalog__filters" });
  let pending: AbortController | undefined;

  const update = async (patch: Partial<CatalogQuery>) => {
    q = { ...q, ...patch };
    history.pushState(null, "", `/shop${catalogSearch(q)}`);
    if (patch.q) app.tracker.track("search", { query: patch.q });
    pending?.abort();
    const ctl = (pending = new AbortController());
    results.setAttribute("aria-busy", "true");
    mount(results, skeletonCards(q.pageSize));
    try {
      view = await loadCatalog(app.api, q, ctl.signal);
      if (!ctl.signal.aborted) render();
    } catch (err) {
      if (!ctl.signal.aborted) mount(results, errorState(err, () => void update({})));
    } finally {
      if (!ctl.signal.aborted) results.removeAttribute("aria-busy");
    }
  };

  const render = () => {
    heading.textContent = q.q ? `Results for “${q.q}”` : q.category ? humanize(q.category) : "Shop";
    summary.textContent = plural(view.total, "product");
    // Collapsed on small screens so products stay above the fold; always open on wide layouts.
    const wide = matchMedia("(min-width: 960px)").matches;
    const wasOpen = wide || (aside.querySelector("details")?.open ?? false);
    mount(
      aside,
      h("details", { class: "filters-disclosure", open: wasOpen }, h("summary", { class: "btn btn--ghost" }, "Filters and sort"), filtersPanel(q, view.categories, view.facets?.categories, (patch) => void update(patch))),
    );
    if (!view.items.length) {
      mount(
        results,
        emptyState(
          "No products match",
          view.didYouMean ? `Did you mean “${view.didYouMean}”?` : "Try a broader search or clear the filters.",
          view.didYouMean
            ? h("button", { type: "button", class: "btn btn--ghost", onClick: () => void update({ q: view.didYouMean, page: 1 }) }, `Search for ${view.didYouMean}`)
            : h("button", { type: "button", class: "btn btn--ghost", onClick: () => void update({ q: "", category: undefined, minPrice: undefined, maxPrice: undefined, page: 1 }) }, "Clear filters"),
        ),
      );
      return;
    }
    mount(
      results,
      h("div", { class: "grid grid--products" }, view.items.map((p) => productCard(app, p))),
      pagination(view.page, view.pageCount, (page) => {
        void update({ page });
        heading.scrollIntoView({ block: "start" });
      }),
    );
  };

  if (q.q) app.tracker.track("search", { query: q.q });
  render();
  return h("section", { class: "page catalog" }, h("header", { class: "page__head" }, heading, summary), h("div", { class: "catalog__layout" }, aside, results));
}
