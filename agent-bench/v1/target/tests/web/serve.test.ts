import { beforeAll, describe, expect, test } from "bun:test";
import { CONTENT_SECURITY_POLICY, createWebHandler } from "../../src/web/serve";

let web: (req: Request) => Promise<Response | undefined>;
const get = (path: string, init?: RequestInit) => web(new Request(`http://shop.test${path}`, init));

beforeAll(async () => {
  web = await createWebHandler();
});

describe("createWebHandler", () => {
  test("serves the SPA shell with security headers", async () => {
    const res = (await get("/"))!;
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toContain("text/html");
    expect(res.headers.get("content-security-policy")).toBe(CONTENT_SECURITY_POLICY);
    expect(CONTENT_SECURITY_POLICY).toContain("script-src 'self'");
    expect(res.headers.get("x-content-type-options")).toBe("nosniff");
    const html = await res.text();
    expect(html).toContain('<script type="module" src="/assets/app.js">');
    expect(html).not.toMatch(/<script>|<style|style=/);
  });

  test("client routes get the shell, including /order/:id", async () => {
    for (const path of ["/shop", "/shop/p/TEA-001", "/cart", "/checkout", "/order/o1", "/account/orders", "/login", "/admin/analytics"]) {
      expect((await get(path))?.headers.get("content-type")).toContain("text/html");
    }
  });

  test("serves the bundle as JavaScript with an ETag and honours If-None-Match", async () => {
    const res = (await get("/assets/app.js"))!;
    expect(res.headers.get("content-type")).toContain("javascript");
    expect((await res.text()).length).toBeGreaterThan(1000);
    const etag = res.headers.get("etag")!;
    expect((await get("/assets/app.js", { headers: { "if-none-match": etag } }))!.status).toBe(304);
  });

  test("serves CSS, images and the favicon", async () => {
    expect((await get("/assets/app.css"))!.headers.get("content-type")).toContain("text/css");
    const img = (await get("/assets/img/tea.svg"))!;
    expect(img.headers.get("content-type")).toBe("image/svg+xml");
    expect(await img.text()).toContain("<svg");
    expect((await get("/favicon.svg"))!.status).toBe(200);
  });

  test("leaves API and unknown paths to the API handler", async () => {
    for (const path of ["/products", "/carts/c1", "/orders/o1", "/api/x", "/health", "/assets/img/../serve.ts", "/assets/img/nope.svg"]) {
      expect(await get(path)).toBeUndefined();
    }
    expect(await get("/cart", { method: "POST" })).toBeUndefined();
  });
});
