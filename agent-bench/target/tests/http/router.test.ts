import { expect, test } from "bun:test";
import { readBody } from "../../src/http/body";
import type { RouteContext } from "../../src/http/context";
import { requireCustomerAccess, requireRole } from "../../src/http/guards";
import { matchPattern, Router, splitPath } from "../../src/http/router";
import { json } from "../../src/http/respond";
import { createDeps } from "../../src/server";
import { DomainError } from "../../src/util/result";
import { int, object } from "../../src/util/schema";

const deps = createDeps();
function call(router: Router, method: string, path: string, body?: string, principal?: RouteContext["principal"]) {
  const req = new Request(`http://test${path}`, { method, body });
  const url = new URL(req.url);
  return router.handle({ req, url, query: url.searchParams, deps, requestId: "t1", principal });
}

test("matchPattern handles params, literals and splats", () => {
  expect(matchPattern(splitPath("/api/customers/:id"), splitPath("/api/customers/cus_1"))).toEqual({ id: "cus_1" });
  expect(matchPattern(splitPath("/api/customers/:id"), splitPath("/api/customers/cus_1/x"))).toBeUndefined();
  expect(matchPattern(splitPath("/api/files/*rest"), splitPath("/api/files/a/b.txt"))).toEqual({ rest: "a/b.txt" });
  expect(splitPath("/api/search/caf%C3%A9")).toEqual(["api", "search", "café"]);
});

test("routes in registration order; unknown paths fall through; wrong method is 405", async () => {
  const r = new Router()
    .get("/api/things/new", () => json({ which: "literal" }))
    .get("/api/things/:id", (ctx) => json({ which: ctx.params.id }));
  expect(await (await call(r, "GET", "/api/things/new"))!.json()).toEqual({ which: "literal" });
  expect(await (await call(r, "GET", "/api/things/7"))!.json()).toEqual({ which: "7" });
  expect(await call(r, "GET", "/api/other")).toBeUndefined();
  const res = (await call(r, "DELETE", "/api/things/7"))!;
  expect(res.status).toBe(405);
  expect((await res.json()).allowed).toEqual(["GET"]);
});

test("DomainErrors become JSON errors, other errors propagate", async () => {
  const r = new Router()
    .get("/api/missing", () => { throw DomainError.notFound("widget", "w1"); })
    .get("/api/crash", () => { throw new Error("kaput"); });
  const res = (await call(r, "GET", "/api/missing"))!;
  expect(res.status).toBe(404);
  expect(await res.json()).toEqual({ error: "widget not found: w1", code: "not_found" });
  await expect(call(r, "GET", "/api/crash")).rejects.toThrow("kaput");
});

test("middleware wraps handlers in order", async () => {
  const seen: string[] = [];
  const r = new Router()
    .use(async (_c, next) => { seen.push("outer"); const res = await next(); res.headers.set("x-outer", "1"); return res; })
    .use(async (_c, next) => { seen.push("inner"); return next(); })
    .get("/api/x", () => { seen.push("handler"); return json({}); });
  const res = (await call(r, "GET", "/api/x"))!;
  expect(seen).toEqual(["outer", "inner", "handler"]);
  expect(res.headers.get("x-outer")).toBe("1");
});

test("readBody validates JSON bodies and rejects malformed ones", async () => {
  const r = new Router().post("/api/qty", async (ctx) => json(await readBody(ctx, object({ qty: int({ min: 1 }) }))));
  expect(await (await call(r, "POST", "/api/qty", '{"qty":2}'))!.json()).toEqual({ qty: 2 });
  const bad = (await call(r, "POST", "/api/qty", "{oops"))!;
  expect(bad.status).toBe(400);
  const invalid = await (await call(r, "POST", "/api/qty", '{"qty":0}'))!.json();
  expect(invalid.issues).toEqual([{ path: "qty", message: "must be >= 1" }]);
  const big = (await call(r, "POST", "/api/qty", JSON.stringify({ qty: 1, pad: "x".repeat(70_000) })))!;
  expect(big.status).toBe(413);
});

test("guards", async () => {
  const r = new Router()
    .get("/api/staff", (ctx) => json(requireRole(ctx, "staff").role))
    .get("/api/customers/:id", (ctx) => json(requireCustomerAccess(ctx, ctx.params.id).userId));
  const customer = { userId: "u1", email: "a@b.c", role: "customer" as const, customerId: "cus_1", sessionId: "s" };
  expect((await call(r, "GET", "/api/staff"))!.status).toBe(401);
  expect((await call(r, "GET", "/api/staff", undefined, customer))!.status).toBe(403);
  expect((await call(r, "GET", "/api/staff", undefined, { ...customer, role: "admin" }))!.status).toBe(200);
  expect((await call(r, "GET", "/api/customers/cus_1", undefined, customer))!.status).toBe(200);
  expect((await call(r, "GET", "/api/customers/cus_2", undefined, customer))!.status).toBe(403);
});
