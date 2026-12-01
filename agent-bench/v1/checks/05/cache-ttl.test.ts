import { expect, test } from "bun:test";
import { LruCache } from "../../src/cache";

function clock() {
  let t = 1_000;
  return { now: () => t, advance: (ms: number) => { t += ms; } };
}

test("default ttl expires entries", () => {
  const c = clock();
  const cache = new LruCache<string, number>(10, { ttlMs: 100, now: c.now });
  cache.set("a", 1);
  c.advance(99);
  expect(cache.get("a")).toBe(1);
  c.advance(1);
  expect(cache.get("a")).toBeUndefined();
  expect(cache.has("a")).toBe(false);
});

test("per-entry ttl overrides default, no ttl means forever", () => {
  const c = clock();
  const cache = new LruCache<string, number>(10, { now: c.now });
  cache.set("forever", 1);
  cache.set("short", 2, 50);
  c.advance(10_000_000);
  expect(cache.get("forever")).toBe(1);
  expect(cache.get("short")).toBeUndefined();
});

test("size ignores expired entries and prune removes them", () => {
  const c = clock();
  const cache = new LruCache<string, number>(10, { ttlMs: 100, now: c.now });
  cache.set("a", 1);
  cache.set("b", 2, 1000);
  cache.set("c", 3);
  c.advance(150);
  expect(cache.size).toBe(1);
  expect(cache.prune()).toBe(2);
  expect(cache.prune()).toBe(0);
  expect(cache.size).toBe(1);
});

test("set refreshes the expiry and LRU still works", () => {
  const c = clock();
  const cache = new LruCache<string, number>(2, { ttlMs: 100, now: c.now });
  cache.set("a", 1);
  c.advance(80);
  cache.set("a", 11);
  c.advance(80);
  expect(cache.get("a")).toBe(11);
  cache.set("b", 2);
  cache.get("a");
  cache.set("c", 3);
  expect(cache.has("b")).toBe(false);
  expect(cache.has("a")).toBe(true);
});

test("expired entries do not count toward capacity", () => {
  const c = clock();
  const cache = new LruCache<string, number>(2, { now: c.now });
  cache.set("old", 0, 10);
  cache.set("keep", 1);
  c.advance(20);
  cache.set("new", 2);
  expect(cache.get("keep")).toBe(1);
  expect(cache.get("new")).toBe(2);
});

test("constructor without options still works", () => {
  const cache = new LruCache<string, number>(1);
  cache.set("a", 1);
  expect(cache.get("a")).toBe(1);
});
