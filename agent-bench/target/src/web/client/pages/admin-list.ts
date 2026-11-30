import { h, mount } from "../core/dom";
import { plural } from "../core/format";
import { skeletonLines } from "../core/skeleton";
import { pagination } from "../components/pagination";
import { emptyState, errorState } from "../components/states";
import type { PageOf } from "../types";

export const ADMIN_PAGE_SIZE = 20;

export interface PagedList {
  el: HTMLElement;
  /** Reloads; `fromStart` jumps back to page 1 (after a filter change). */
  reload(fromStart?: boolean): Promise<void>;
}

/** Server-paginated list with loading, empty and error states (admin tables). */
export function pagedList<T>(opts: { load(limit: number, offset: number): Promise<PageOf<T>>; render(items: T[]): Node; emptyTitle: string }): PagedList {
  const el = h("div", { class: "stack" });
  let page = 1;
  let seq = 0;

  const reload = async (fromStart = false) => {
    if (fromStart) page = 1;
    const mine = ++seq;
    el.setAttribute("aria-busy", "true");
    mount(el, skeletonLines(6));
    try {
      const res = await opts.load(ADMIN_PAGE_SIZE, (page - 1) * ADMIN_PAGE_SIZE);
      if (mine !== seq) return;
      const pages = Math.max(1, Math.ceil(res.total / ADMIN_PAGE_SIZE));
      mount(
        el,
        res.items.length ? opts.render(res.items) : emptyState(opts.emptyTitle),
        h("p", { class: "muted small" }, plural(res.total, "result")),
        pagination(page, pages, (p) => ((page = p), void reload())),
      );
    } catch (err) {
      if (mine === seq) mount(el, errorState(err, () => void reload()));
    } finally {
      if (mine === seq) el.removeAttribute("aria-busy");
    }
  };

  return { el, reload };
}

export function query(params: Record<string, string | number | undefined>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== "") p.set(k, String(v));
  return p.toString();
}
