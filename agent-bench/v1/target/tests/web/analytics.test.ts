import { describe, expect, test } from "bun:test";
import { memoryStorage } from "../../src/web/client/core/storage";
import { Tracker, type TrackedEvent } from "../../src/web/client/services/analytics";

function setup(opts: { fail?: boolean } = {}) {
  const sent: TrackedEvent[][] = [];
  let scheduled: (() => void) | undefined;
  let n = 0;
  const storage = memoryStorage();
  const tracker = new Tracker({
    storage,
    send: async (events) => {
      if (opts.fail) throw new Error("offline");
      sent.push(events);
    },
    now: () => new Date("2026-11-30T10:00:00Z"),
    newId: () => `id${++n}`,
    schedule: (fn) => ((scheduled = fn), () => (scheduled = undefined)),
    batchSize: 3,
  });
  return { tracker, sent, storage, fire: () => scheduled?.() };
}

describe("Tracker", () => {
  test("keeps one session id per tab session", () => {
    const { tracker, storage } = setup();
    expect(tracker.sessionId).toBe("id1");
    expect(new Tracker({ storage, send: async () => {} }).sessionId).toBe("id1");
  });

  test("flushes on the timer and when the batch is full", async () => {
    const { tracker, sent, fire } = setup();
    tracker.track("page_view", { path: "/shop" });
    expect(sent).toHaveLength(0);
    fire();
    await Bun.sleep(0);
    expect(sent[0]).toEqual([{ eventId: "id2", type: "page_view", sessionId: "id1", at: "2026-11-30T10:00:00.000Z", path: "/shop" }]);
    tracker.track("product_view", { sku: "TEA-001" });
    tracker.track("add_to_cart", { sku: "TEA-001" });
    tracker.track("checkout_start");
    await Bun.sleep(0);
    expect(sent[1].map((e) => e.type)).toEqual(["product_view", "add_to_cart", "checkout_start"]);
  });

  test("send failures drop the batch instead of throwing", async () => {
    const { tracker } = setup({ fail: true });
    tracker.track("search", { query: "tea" });
    await tracker.flush();
    expect(tracker.pending()).toBe(0);
  });
});
