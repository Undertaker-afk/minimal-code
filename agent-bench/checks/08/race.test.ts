import { expect, test } from "bun:test";
import { Inventory, type StockWriter } from "../../src/inventory";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function slowWriter(ms: number) {
  const writes: [string, number][] = [];
  const w: StockWriter = { async write(sku, n) { await sleep(ms * Math.random()); writes.push([sku, n]); } };
  return { w, writes };
}

test("concurrent reservations never oversell", async () => {
  const { w, writes } = slowWriter(10);
  const inv = new Inventory(w);
  inv.setStock("A", 5);
  const results = await Promise.all(Array.from({ length: 12 }, () => inv.reserve("A", 1)));
  expect(results.filter(Boolean)).toHaveLength(5);
  expect(inv.available("A")).toBe(0);
  expect(writes.at(-1)).toEqual(["A", 0]);
  expect(writes.map((x) => x[1])).toEqual([4, 3, 2, 1, 0]);
});

test("mixed reserve and release stay consistent", async () => {
  const { w } = slowWriter(5);
  const inv = new Inventory(w);
  inv.setStock("A", 3);
  const ops: Promise<unknown>[] = [];
  for (let i = 0; i < 10; i++) {
    ops.push(inv.reserve("A", 1));
    ops.push(inv.release("A", 1));
  }
  const res = await Promise.all(ops);
  const reserved = res.filter((x) => x === true).length;
  expect(inv.available("A")).toBe(3 + 10 - reserved);
});

test("a failing write changes nothing and does not block later calls", async () => {
  let fail = true;
  const inv = new Inventory({ async write() { await sleep(2); if (fail) { fail = false; throw new Error("db down"); } } });
  inv.setStock("A", 2);
  const first = inv.reserve("A", 1);
  const second = inv.reserve("A", 2);
  await expect(first).rejects.toThrow("db down");
  expect(await second).toBe(true);
  expect(inv.available("A")).toBe(0);
});

test("different skus are not serialized against each other", async () => {
  const inv = new Inventory({ async write() { await sleep(60); } });
  inv.setStock("A", 1);
  inv.setStock("B", 1);
  const t0 = performance.now();
  expect(await Promise.all([inv.reserve("A", 1), inv.reserve("B", 1)])).toEqual([true, true]);
  expect(performance.now() - t0).toBeLessThan(110);
});
