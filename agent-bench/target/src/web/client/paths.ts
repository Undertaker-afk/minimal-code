import { buildPath } from "./core/router";

/**
 * Client-side routes. Shared by the browser router and the server (which answers these paths
 * with index.html). Note `/order/:id` is singular: `/orders/:id` is the JSON API.
 */
export const ROUTES = {
  home: "/",
  shop: "/shop",
  product: "/shop/p/:sku",
  cart: "/cart",
  checkout: "/checkout",
  order: "/order/:id",
  account: "/account",
  accountTab: "/account/:tab",
  login: "/login",
  admin: "/admin",
  adminSection: "/admin/:section",
} as const;

export const CLIENT_PATTERNS: readonly string[] = Object.values(ROUTES);

export const paths = {
  product: (sku: string) => buildPath(ROUTES.product, { sku }),
  order: (id: string) => buildPath(ROUTES.order, { id }),
  accountTab: (tab: string) => buildPath(ROUTES.accountTab, { tab }),
  admin: (section: string) => buildPath(ROUTES.adminSection, { section }),
  login: (next?: string) => (next ? `/login?next=${encodeURIComponent(next)}` : "/login"),
};
