import { expect, test } from "bun:test";
import { can, permissionsOf } from "../../src/auth/permissions";
import { assertPasswordPolicy, cheapHasher } from "../../src/auth/password";
import { SlidingWindowLimiter } from "../../src/auth/rate-limit";
import { SessionStore } from "../../src/auth/sessions";
import { bearerToken, clientIp } from "../../src/auth/tokens";
import { ManualClock } from "../../src/util/clock";

test("permission matrix", () => {
  expect(can("staff", "orders:read")).toBe(true);
  expect(can("staff", "flags:write")).toBe(false);
  expect(can("admin", "flags:write")).toBe(true);
  expect(can("customer", "customers:read")).toBe(false);
  expect(permissionsOf("admin").length).toBeGreaterThan(permissionsOf("staff").length);
});

test("bearer token parsing", () => {
  expect(bearerToken("Bearer abc-DEF_123")).toBe("abc-DEF_123");
  expect(bearerToken("bearer  xyz ")).toBe("xyz");
  expect(bearerToken("Basic dXNlcjpwYXNz")).toBeUndefined();
  expect(bearerToken("Bearer")).toBeUndefined();
  expect(bearerToken(null)).toBeUndefined();
});

test("client ip from x-forwarded-for or local", () => {
  expect(clientIp(new Request("http://x", { headers: { "x-forwarded-for": "9.9.9.9, 10.0.0.1" } }))).toBe("9.9.9.9");
  expect(clientIp(new Request("http://x"))).toBe("local");
});

test("password policy", () => {
  expect(() => assertPasswordPolicy("1234567")).toThrow("at least 8");
  expect(() => assertPasswordPolicy("aaaaaaaaaa")).toThrow("single character");
  expect(() => assertPasswordPolicy("me@example.com", "ME@example.com")).toThrow("email");
  expect(() => assertPasswordPolicy("good password")).not.toThrow();
});

test("cheap hasher round-trips", async () => {
  const hash = await cheapHasher.hash("secret pass");
  expect(hash).not.toContain("secret");
  expect(await cheapHasher.verify("secret pass", hash)).toBe(true);
  expect(await cheapHasher.verify("other pass", hash)).toBe(false);
});

test("sliding window limiter", () => {
  const clock = new ManualClock();
  const limiter = new SlidingWindowLimiter(clock, 2, 1_000);
  limiter.record("k");
  clock.advance(600);
  limiter.record("k");
  expect(limiter.check("k")).toEqual({ allowed: false, retryAfterMs: 400 });
  clock.advance(401);
  expect(limiter.check("k").allowed).toBe(true);
  limiter.reset("k");
  expect(limiter.check("k").allowed).toBe(true);
});

test("sessions respect the absolute max age and per-user revocation", () => {
  const clock = new ManualClock();
  const store = new SessionStore(clock, { ttlMs: 1_000, maxAgeMs: 2_500 });
  const { token } = store.create("usr_1");
  store.create("usr_1");
  for (let i = 0; i < 2; i++) {
    clock.advance(900);
    expect(store.touch(token)).toBeDefined();
  }
  clock.advance(800); // 2600ms after login: beyond max age despite activity
  expect(store.touch(token)).toBeUndefined();
  expect(store.revokeAllForUser("usr_1")).toBe(1);
  expect(store.size).toBe(0);
});
