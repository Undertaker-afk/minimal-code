import { describe, expect, test } from "bun:test";
import { ManualClock } from "../../src/util/clock";
import { ReplayGuard, signPayload, verifySignature } from "../../src/payments/webhooks";

const now = new Date("2026-03-10T10:00:00Z");
const ts = Math.floor(now.getTime() / 1000);

describe("webhook signatures", () => {
  test("accepts a fresh valid signature", () => {
    expect(() => verifySignature(signPayload("sec", "{}", ts), "{}", "sec", now)).not.toThrow();
  });

  test("rejects tampered body, wrong secret, stale timestamp and garbage", () => {
    const header = signPayload("sec", "{}", ts);
    expect(() => verifySignature(header, '{"x":1}', "sec", now)).toThrow("mismatch");
    expect(() => verifySignature(header, "{}", "other", now)).toThrow("mismatch");
    expect(() => verifySignature(signPayload("sec", "{}", ts - 301), "{}", "sec", now)).toThrow("tolerance");
    expect(() => verifySignature("t=abc,v1=zz", "{}", "sec", now)).toThrow("malformed");
    expect(() => verifySignature(null, "{}", "sec", now)).toThrow("malformed");
  });

  test("replay guard remembers ids for a while", () => {
    const clock = new ManualClock(now);
    const guard = new ReplayGuard(clock);
    expect(guard.firstDelivery("evt_1")).toBe(true);
    expect(guard.firstDelivery("evt_1")).toBe(false);
    clock.advance(11 * 60 * 1000);
    expect(guard.firstDelivery("evt_1")).toBe(true);
  });
});
