import { expect, test } from "bun:test";
import { EventBus } from "../../src/util/event-bus";
import { KeyedMutex, Mutex } from "../../src/util/mutex";
import { backoffDelay, retry } from "../../src/util/retry";

const tick = () => new Promise((r) => setTimeout(r, 1));

test("mutex runs sections in call order and survives a rejection", async () => {
  const m = new Mutex();
  const log: string[] = [];
  const a = m.run(async () => { await tick(); log.push("a"); });
  const b = m.run(async () => { log.push("b"); throw new Error("boom"); });
  const c = m.run(() => { log.push("c"); return 3; });
  await a;
  await expect(b).rejects.toThrow("boom");
  expect(await c).toBe(3);
  expect(log).toEqual(["a", "b", "c"]);
});

test("keyed mutex serializes per key and cleans up", async () => {
  const km = new KeyedMutex<string>();
  const order: string[] = [];
  await Promise.all([
    km.run("x", async () => { await tick(); order.push("x1"); }),
    km.run("y", () => { order.push("y1"); }),
    km.run("x", () => { order.push("x2"); }),
  ]);
  expect(order).toEqual(["y1", "x1", "x2"]);
  expect(km.size).toBe(0);
});

test("backoff grows exponentially up to the cap", () => {
  const p = { baseMs: 100, factor: 2, maxMs: 500, jitter: 0 };
  expect([1, 2, 3, 4, 5].map((n) => backoffDelay(n, p))).toEqual([100, 200, 400, 500, 500]);
  expect(backoffDelay(1, { ...p, jitter: 0.5 }, () => 0)).toBe(50);
});

test("retry stops on success and respects retryIf", async () => {
  const sleeps: number[] = [];
  const sleep = async (ms: number) => { sleeps.push(ms); };
  let calls = 0;
  const v = await retry(async () => { if (++calls < 3) throw new Error("flaky"); return "ok"; }, { attempts: 5, sleep });
  expect(v).toBe("ok");
  expect(sleeps).toHaveLength(2);
  await expect(retry(async () => { throw new Error("fatal"); }, { attempts: 5, sleep, retryIf: () => false })).rejects.toThrow("fatal");
});

test("event bus isolates handler failures and drains async handlers", async () => {
  const errors: string[] = [];
  const bus = new EventBus<{ ping: { n: number } }>((event) => errors.push(event));
  const seen: number[] = [];
  bus.on("ping", () => { throw new Error("sync fail"); });
  const off = bus.on("ping", async ({ n }) => { await tick(); seen.push(n); });
  bus.emit("ping", { n: 1 });
  await bus.drain();
  expect(seen).toEqual([1]);
  expect(errors).toEqual(["ping"]);
  off();
  expect(bus.listenerCount("ping")).toBe(1);
});
