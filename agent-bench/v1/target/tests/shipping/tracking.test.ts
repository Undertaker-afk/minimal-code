import { describe, expect, test } from "bun:test";
import { nextEvent, type TrackingEvent } from "../../src/shipping/tracking";
import { TrackingNumberIssuer, carrierOfTrackingNumber, isValidTrackingNumber, mod10Check, upsCheck } from "../../src/shipping/tracking-number";
import { CARRIERS } from "../../src/shipping/carriers";

describe("tracking numbers", () => {
  test("check digit algorithms match known values", () => {
    expect(upsCheck("1Z999AA1012345678")).toBe(4);
    expect(isValidTrackingNumber("1Z999AA10123456784", "UPS")).toBe(true);
    expect(mod10Check("12345678901")).toBe(2); // weighted sum 98
  });

  test("issued numbers are valid, unique and recognised by carrier", () => {
    const issuer = new TrackingNumberIssuer();
    for (const carrier of CARRIERS) {
      const seen = new Set<string>();
      for (let i = 0; i < 20; i++) {
        const n = issuer.issue(carrier);
        expect(carrierOfTrackingNumber(n)).toBe(carrier);
        seen.add(n);
      }
      expect(seen.size).toBe(20);
    }
  });

  test("a single mistyped digit is rejected", () => {
    const n = new TrackingNumberIssuer(() => 0.42).issue("DHL");
    const typo = n.slice(0, 3) + ((Number(n[3]) + 1) % 10) + n.slice(4);
    expect(isValidTrackingNumber(n, "DHL")).toBe(true);
    expect(isValidTrackingNumber(n, "GLS")).toBe(false);
    expect(isValidTrackingNumber(typo)).toBe(false);
  });

  test("retries when the random source repeats", () => {
    let calls = 0;
    const issuer = new TrackingNumberIssuer(() => (calls++ < 22 ? 0.1 : 0.7));
    expect(issuer.issue("GLS")).not.toBe(issuer.issue("GLS"));
  });
});

describe("tracking timeline", () => {
  const at = "2026-01-05T10:00:00.000Z";
  const timeline = (...statuses: TrackingEvent["status"][]) =>
    statuses.reduce<TrackingEvent[]>((events, s) => [...events, nextEvent(events, s, at)], []);

  test("moves forward, may skip steps and repeat hub scans", () => {
    const events = timeline("label_created", "in_transit", "in_transit", "delivered");
    expect(events.map((e) => e.status)).toEqual(["label_created", "in_transit", "in_transit", "delivered"]);
    expect(events[3].description).toBe("Parcel delivered");
  });

  test("never goes backwards or past a terminal state", () => {
    expect(() => timeline("label_created", "out_for_delivery", "picked_up")).toThrow("cannot go from out_for_delivery to picked_up");
    expect(() => timeline("label_created", "delivered", "in_transit")).toThrow();
  });

  test("exceptions can recover or end in a return", () => {
    expect(timeline("label_created", "picked_up", "exception", "in_transit").at(-1)!.status).toBe("in_transit");
    expect(timeline("label_created", "picked_up", "exception", "returned").at(-1)!.status).toBe("returned");
    expect(() => timeline("label_created", "returned")).toThrow();
  });
});
