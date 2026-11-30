import { createHmac, timingSafeEqual } from "node:crypto";
import type { Clock } from "../util/clock";
import { DomainError } from "../util/result";
import { literal, object, optional, string } from "../util/schema";
import { TtlMap } from "../util/ttl-map";

export const SIGNATURE_HEADER = "x-shopkeep-signature";
export const TOLERANCE_SECONDS = 5 * 60;

export const webhookEventSchema = object({
  id: string({ min: 1, max: 100 }),
  type: literal("payment_intent.succeeded", "payment_intent.payment_failed"),
  data: object({ intentId: string({ min: 1 }), reason: optional(string({ max: 100 })) }),
});

const hmac = (secret: string, timestamp: number, body: string) =>
  createHmac("sha256", secret).update(`${timestamp}.${body}`).digest("hex");

/** Header value a provider sends: `t=<unix seconds>,v1=<hex hmac>`. */
export function signPayload(secret: string, body: string, timestamp: number): string {
  return `t=${timestamp},v1=${hmac(secret, timestamp, body)}`;
}

/** Throws DomainError("unauthorized") unless the header is a fresh, valid signature of `body`. */
export function verifySignature(header: string | null, body: string, secret: string, now: Date): void {
  const parts = new Map((header ?? "").split(",").map((kv) => kv.trim().split("=", 2) as [string, string]));
  const t = Number(parts.get("t"));
  const v1 = parts.get("v1") ?? "";
  if (!Number.isInteger(t) || !/^[0-9a-f]{64}$/.test(v1)) throw new DomainError("unauthorized", "missing or malformed webhook signature");
  if (Math.abs(now.getTime() / 1000 - t) > TOLERANCE_SECONDS) throw new DomainError("unauthorized", "webhook timestamp outside tolerance");
  const expected = Buffer.from(hmac(secret, t, body), "hex");
  if (!timingSafeEqual(expected, Buffer.from(v1, "hex"))) throw new DomainError("unauthorized", "webhook signature mismatch");
}

/** Remembers delivered event ids for longer than the signature tolerance, so replays are ignored. */
export class ReplayGuard {
  private readonly seen: TtlMap<string, true>;

  constructor(clock: Clock) {
    this.seen = new TtlMap(2 * TOLERANCE_SECONDS * 1000, () => clock.now().getTime());
  }

  /** True the first time an id is seen. */
  firstDelivery(eventId: string): boolean {
    if (this.seen.get(eventId)) return false;
    this.seen.set(eventId, true);
    return true;
  }
}
