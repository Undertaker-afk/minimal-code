import { expect, test } from "bun:test";
import { groupBy, sortBy, topN } from "../../src/util/collections";
import { humanCode, IdSequence } from "../../src/util/ids";
import { memoize } from "../../src/util/memo";
import { decodeCursor, encodeCursor, pageRequest, paginate } from "../../src/util/pagination";
import { fold, mask, slugify, truncate } from "../../src/util/text";
import { TtlMap } from "../../src/util/ttl-map";

test("text helpers", () => {
  expect(slugify("Gooseneck Kettle 1.2L")).toBe("gooseneck-kettle-1-2l");
  expect(slugify("  Crème brûlée! ")).toBe("creme-brulee");
  expect(fold("Kaffeemühle")).toBe("kaffeemuhle");
  expect(truncate("abcdef", 4)).toBe("abc…");
  expect(mask("4242424242424242")).toBe("••••••••••••4242");
});

test("ids", () => {
  const seq = new IdSequence("cus");
  expect([seq.take(), seq.take()]).toEqual(["cus_1", "cus_2"]);
  const code = humanCode(10);
  expect(code).toMatch(/^[A-HJ-NP-Z2-9]{10}$/);
});

test("pagination", () => {
  const req = pageRequest(new URLSearchParams("limit=2&offset=1"));
  expect(paginate([1, 2, 3, 4], req)).toEqual({ items: [2, 3], total: 4, limit: 2, offset: 1 });
  expect(pageRequest(new URLSearchParams())).toEqual({ limit: 25, offset: 0 });
  expect(() => pageRequest(new URLSearchParams("limit=500"))).toThrow(/limit/);
  expect(decodeCursor(encodeCursor("2026-11-30|o12"))).toBe("2026-11-30|o12");
});

test("collections", () => {
  const rows = [{ c: "tea", n: 3 }, { c: "kitchen", n: 1 }, { c: "tea", n: 2 }];
  expect([...groupBy(rows, (r) => r.c).keys()]).toEqual(["tea", "kitchen"]);
  expect(sortBy(rows, (r) => r.c, (r) => r.n).map((r) => r.n)).toEqual([1, 2, 3]);
  expect(topN(rows, 1, (r) => r.n)[0].n).toBe(3);
});

test("memoize caches by derived key", () => {
  let calls = 0;
  const upper = memoize((s: string) => { calls++; return s.toUpperCase(); }, (s) => s.toLowerCase());
  expect(upper("de")).toBe("DE");
  expect(upper("DE")).toBe("DE");
  expect(calls).toBe(1);
  upper.clear();
  upper("de");
  expect(calls).toBe(2);
});

test("ttl map expires lazily and sweeps", () => {
  let t = 0;
  const m = new TtlMap<string, number>(100, () => t);
  m.set("a", 1);
  m.set("b", 2, 500);
  t = 100;
  expect(m.get("a")).toBeUndefined();
  expect(m.get("b")).toBe(2);
  t = 600;
  expect(m.sweep()).toBe(1);
  expect(m.size).toBe(0);
});
