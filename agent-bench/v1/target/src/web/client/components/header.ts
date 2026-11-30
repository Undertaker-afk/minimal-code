import type { App } from "../app";
import { h, mount } from "../core/dom";
import { formatPrice, plural } from "../core/format";

function navLink(href: string, label: string): HTMLAnchorElement {
  return h("a", { href, class: "nav__link" }, label);
}

/** Site header with primary nav, header search and a live cart count. */
export function renderHeader(root: HTMLElement, app: App): { setActive(path: string): void } {
  const badge = h("span", { class: "badge", "aria-hidden": "true" });
  const cartLabel = h("span", { class: "visually-hidden", "aria-live": "polite" });
  const cartLink = h("a", { href: "/cart", class: "nav__link nav__cart" }, "Cart", badge, cartLabel);
  const account = h("span", { class: "nav__account" });
  const search = h("input", { type: "search", name: "q", placeholder: "Search products", "aria-label": "Search products", autocomplete: "off" });

  const updateCart = () => {
    const n = app.cart.count();
    badge.textContent = n ? String(n) : "";
    badge.hidden = n === 0;
    cartLabel.textContent = `, ${plural(n, "item")}`;
  };
  const updateAccount = () => {
    const user = app.session.user;
    mount(account, app.session.isStaff() && navLink("/admin", "Admin"), user ? navLink("/account", "Account") : navLink("/login", "Sign in"));
  };

  const threshold = app.flags.settings.freeShippingThreshold;
  const banner =
    app.flags.enabled("promo_banner") && threshold
      ? h("p", { class: "promo-banner" }, `Free shipping on orders over ${formatPrice(threshold)}`)
      : null;

  mount(
    root,
    banner,
    h(
      "div",
      { class: "site-header__inner" },
      h("a", { href: "/", class: "brand", "aria-label": `${app.flags.settings.shopName} home` }, h("img", { src: "/favicon.svg", alt: "", width: 22, height: 22 }), h("span", { class: "brand__name" }, app.flags.settings.shopName)),
      h(
        "form",
        {
          class: "header-search",
          role: "search",
          onSubmit: (e: SubmitEvent) => {
            e.preventDefault();
            const q = search.value.trim();
            app.nav.navigate(q ? `/shop?q=${encodeURIComponent(q)}` : "/shop");
          },
        },
        search,
      ),
      h("nav", { class: "nav", "aria-label": "Primary" }, navLink("/shop", "Shop"), account, cartLink),
    ),
  );

  updateCart();
  updateAccount();
  app.cart.subscribe(updateCart);
  app.session.subscribe(updateAccount);

  return {
    setActive(path) {
      for (const a of root.querySelectorAll<HTMLAnchorElement>(".nav__link")) {
        const href = a.getAttribute("href") ?? "";
        const active = path === href || (href !== "/" && path.startsWith(`${href}/`));
        if (active) a.setAttribute("aria-current", "page");
        else a.removeAttribute("aria-current");
      }
      const q = new URL(location.href).searchParams.get("q");
      if (document.activeElement !== search) search.value = path === "/shop" ? q ?? "" : "";
    },
  };
}
