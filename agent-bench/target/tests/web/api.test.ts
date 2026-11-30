import { describe, expect, test } from "bun:test";
import { ApiError, createApi, normalizeError } from "../../src/web/client/core/api";

describe("normalizeError", () => {
  test("{error: string}", () => {
    const e = normalizeError(404, { error: "cart not found" });
    expect(e).toBeInstanceOf(ApiError);
    expect([e.status, e.message, e.code]).toEqual([404, "cart not found", undefined]);
  });

  test("{error: {code, message}}", () => {
    const e = normalizeError(409, { error: { code: "conflict", message: "already applied" } });
    expect([e.message, e.code]).toEqual(["already applied", "conflict"]);
  });

  test("{error: string, code}", () => {
    const e = normalizeError(400, { error: "invalid email", code: "invalid", issues: [] });
    expect([e.message, e.code]).toEqual(["invalid email", "invalid"]);
  });

  test("non-JSON or unknown bodies fall back to a status message", () => {
    expect(normalizeError(500, undefined).message).toBe("Something went wrong on our side.");
    expect(normalizeError(429, "nope").message).toMatch(/too many/i);
    expect(normalizeError(418, { foo: 1 }).message).toBe("Request failed (418).");
  });
});

describe("createApi", () => {
  test("sends the bearer token and JSON body", async () => {
    let seen: RequestInit | undefined;
    const api = createApi({
      token: () => "tok_1",
      fetch: (async (_url: string, init: RequestInit) => ((seen = init), new Response('{"ok":true}'))) as unknown as typeof fetch,
    });
    expect(await api.post<{ ok: boolean }>("/api/x", { a: 1 })).toEqual({ ok: true });
    const headers = seen!.headers as Record<string, string>;
    expect(headers.authorization).toBe("Bearer tok_1");
    expect(headers["content-type"]).toBe("application/json");
    expect(seen!.body).toBe('{"a":1}');
  });

  test("omits authorization when signed out and handles 204", async () => {
    let seen: RequestInit | undefined;
    const api = createApi({ fetch: (async (_u: string, init: RequestInit) => ((seen = init), new Response(null, { status: 204 }))) as unknown as typeof fetch });
    await api.del("/api/account");
    expect((seen!.headers as Record<string, string>).authorization).toBeUndefined();
  });

  test("throws normalized errors for HTML error pages and network failures", async () => {
    const html = createApi({ fetch: (async () => new Response("<h1>Bad gateway</h1>", { status: 502 })) as unknown as typeof fetch });
    await expect(html.get("/x")).rejects.toMatchObject({ status: 502, message: "Something went wrong on our side." });
    const down = createApi({ fetch: (async () => { throw new TypeError("fetch failed"); }) as unknown as typeof fetch });
    await expect(down.get("/x")).rejects.toMatchObject({ status: 0 });
  });
});
