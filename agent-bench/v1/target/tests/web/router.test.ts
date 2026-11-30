import { describe, expect, test } from "bun:test";
import { buildPath, matchPattern, matchRoute } from "../../src/web/client/core/router";
import { CLIENT_PATTERNS, paths } from "../../src/web/client/paths";

const routes = [
  { pattern: "/", name: "home" },
  { pattern: "/shop/p/:sku", name: "product" },
  { pattern: "/account", name: "account" },
  { pattern: "/account/:tab", name: "accountTab" },
];

describe("router matching", () => {
  test("matches static and parameterized routes", () => {
    expect(matchRoute(routes, "/")?.route.name).toBe("home");
    expect(matchRoute(routes, "/shop/p/TEA-001")).toEqual({ route: routes[1], params: { sku: "TEA-001" } });
    expect(matchRoute(routes, "/account/")?.route.name).toBe("account");
    expect(matchRoute(routes, "/account/orders")?.params).toEqual({ tab: "orders" });
  });

  test("decodes params and rejects malformed encodings", () => {
    expect(matchPattern("/order/:id", "/order/o%2012")).toEqual({ id: "o 12" });
    expect(matchPattern("/order/:id", "/order/%E0%A4%A")).toBeNull();
  });

  test("returns null for unknown or longer paths", () => {
    expect(matchRoute(routes, "/shop/p")).toBeNull();
    expect(matchRoute(routes, "/shop/p/a/b")).toBeNull();
    expect(matchRoute(routes, "/orders/o1")).toBeNull();
  });

  test("buildPath encodes params and requires all of them", () => {
    expect(buildPath("/shop/p/:sku", { sku: "A/B" })).toBe("/shop/p/A%2FB");
    expect(paths.order("o7")).toBe("/order/o7");
    expect(() => buildPath("/order/:id")).toThrow("missing route param");
  });

  test("client routes never shadow the JSON API", () => {
    for (const api of ["/products", "/products/TEA-001", "/carts/c1", "/orders/o1", "/health", "/api/flags"]) {
      expect(CLIENT_PATTERNS.some((p) => matchPattern(p, api))).toBe(false);
    }
  });
});
