import { mount } from "./dom";
import { skeletonPage } from "./skeleton";

export interface Navigator {
  start(): void;
  navigate(to: string, opts?: { replace?: boolean }): void;
  reload(): void;
  current(): URL;
}

export interface NavigatorOptions {
  outlet: HTMLElement;
  /** Produces the page for a URL. Must respect `signal` for stale navigations. */
  resolve(url: URL, signal: AbortSignal): Promise<Node>;
  afterRender?(url: URL): void;
  siteName: string;
}

const SKELETON_DELAY_MS = 120;

function isInternalLink(a: HTMLAnchorElement, event: MouseEvent): boolean {
  if (event.defaultPrevented || event.button !== 0) return false;
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return false;
  if (a.target && a.target !== "_self") return false;
  if (a.hasAttribute("download") || a.dataset.external !== undefined) return false;
  const url = new URL(a.href, location.href);
  return url.origin === location.origin && !url.pathname.startsWith("/api/") && !url.pathname.startsWith("/assets/");
}

/** History-API router: link interception, popstate, stale-render protection and focus management. */
export function createNavigator(opts: NavigatorOptions): Navigator {
  let controller: AbortController | undefined;

  async function render(focus: boolean): Promise<void> {
    controller?.abort();
    const ctl = (controller = new AbortController());
    const url = new URL(location.href);
    opts.outlet.setAttribute("aria-busy", "true");
    const timer = setTimeout(() => mount(opts.outlet, skeletonPage()), SKELETON_DELAY_MS);
    try {
      const node = await opts.resolve(url, ctl.signal);
      if (ctl.signal.aborted) return;
      mount(opts.outlet, node);
    } finally {
      clearTimeout(timer);
      if (!ctl.signal.aborted) opts.outlet.removeAttribute("aria-busy");
    }
    const heading = opts.outlet.querySelector("h1");
    document.title = heading?.textContent ? `${heading.textContent} · ${opts.siteName}` : opts.siteName;
    if (focus) {
      const target = (heading as HTMLElement | null) ?? opts.outlet;
      target.setAttribute("tabindex", "-1");
      target.focus({ preventScroll: true });
      window.scrollTo(0, 0);
    }
    opts.afterRender?.(url);
  }

  const nav: Navigator = {
    start() {
      document.addEventListener("click", (event) => {
        const a = (event.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
        if (!a || !isInternalLink(a, event)) return;
        event.preventDefault();
        nav.navigate(a.pathname + a.search + a.hash);
      });
      window.addEventListener("popstate", () => void render(true));
      void render(false);
    },
    navigate(to, { replace = false } = {}) {
      const target = new URL(to, location.href);
      if (replace) history.replaceState(null, "", target);
      else history.pushState(null, "", target);
      void render(true);
    },
    reload: () => void render(false),
    current: () => new URL(location.href),
  };
  return nav;
}
