import { describe, expect, test } from "bun:test";
import { Outbox } from "../../src/notifications/outbox";
import { memoryTransports } from "../../src/notifications/transports";

const opts = { maxAttempts: 3, backoff: { baseMs: 1000, factor: 2, maxMs: 60_000, jitter: 0 } };
const t0 = new Date("2026-01-05T09:00:00Z");
const at = (ms: number) => new Date(t0.getTime() + ms);
const msg = { channel: "email" as const, to: "a@x.test", subject: "S", body: "B", template: "welcome" as const };

describe("outbox", () => {
  test("delivers queued messages", async () => {
    const tr = memoryTransports();
    const box = new Outbox(tr, opts);
    box.enqueue(msg, t0);
    expect(await box.process(t0)).toEqual({ sent: 1, failed: 0, dead: 0 });
    expect(tr.email.delivered).toHaveLength(1);
    expect(box.list("sent")[0]).toMatchObject({ attempts: 1, sentAt: t0.toISOString() });
  });

  test("retries with backoff until success", async () => {
    const tr = memoryTransports();
    const box = new Outbox(tr, opts);
    box.enqueue(msg, t0);
    tr.email.failNext(2);
    expect(await box.process(t0)).toEqual({ sent: 0, failed: 1, dead: 0 });
    expect(box.list()[0].nextAttemptAt).toBe(at(1000).toISOString());
    expect(await box.process(at(500))).toEqual({ sent: 0, failed: 0, dead: 0 });
    await box.process(at(1000));
    expect(box.list()[0].nextAttemptAt).toBe(at(3000).toISOString());
    expect(await box.process(at(3000))).toEqual({ sent: 1, failed: 0, dead: 0 });
  });

  test("gives up after max attempts", async () => {
    const tr = memoryTransports();
    const box = new Outbox(tr, opts);
    box.enqueue(msg, t0);
    tr.email.failFor(() => true);
    await box.process(t0);
    await box.process(at(1000));
    expect(await box.process(at(3000))).toEqual({ sent: 0, failed: 0, dead: 1 });
    expect(box.list("dead")[0]).toMatchObject({ attempts: 3, lastError: "email delivery rejected for a@x.test" });
    expect(await box.process(at(999_999))).toEqual({ sent: 0, failed: 0, dead: 0 });
  });

  test("purge removes a recipient's messages", () => {
    const box = new Outbox(memoryTransports(), opts);
    box.enqueue(msg, t0);
    box.enqueue({ ...msg, to: "b@x.test" }, t0);
    expect(box.purge(["A@X.test"])).toBe(1);
    expect(box.list().map((m) => m.to)).toEqual(["b@x.test"]);
  });
});
