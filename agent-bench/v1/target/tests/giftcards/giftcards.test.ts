import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createPlatform } from "../../src/platform/platform";
import { ManualClock } from "../../src/util/clock";
import { GiftCardService } from "../../src/giftcards/service";
import { registerGiftCardRoutes } from "../../src/giftcards/routes";

function setup() {
  const clock = new ManualClock("2026-01-05T09:00:00Z");
  const platform = createPlatform(createDeps(), { clock });
  const service = new GiftCardService(platform);
  return { clock, platform, service };
}

describe("giftcards", () => {
  test("issue creates a card with checksum-valid code and initial balance", () => {
    const { service } = setup();
    const card = service.issue({ amount: 5000, purchaserEmail: "a@b.com", note: "gift" });
    expect(card.id).toMatch(/^gc_/);
    expect(card.code).toMatch(/^[A-Z2-9]{4}-[A-Z2-9]{4}-[A-Z2-9]{4}-[A-Z2-9]{4}$/);
    expect(card.initialBalance).toBe(5000);
    expect(card.balance).toBe(5000);
    expect(card.status).toBe("active");
    expect(card.currency).toBe("EUR");
    expect(card.purchaserEmail).toBe("a@b.com");
  });

  test("issue rejects too-small and too-large amounts", () => {
    const { service } = setup();
    expect(() => service.issue({ amount: 499 })).toThrow();
    expect(() => service.issue({ amount: 200001 })).toThrow();
  });

  test("partial redemption to zero marks card redeemed", () => {
    const { service } = setup();
    const card = service.issue({ amount: 2500 });
    const r = service.redeem({ code: card.code, amount: 2500 });
    expect(r.redeemed).toBe(2500);
    expect(r.remaining).toBe(0);
    expect(r.card.status).toBe("redeemed");
  });

  test("cannot redeem more than balance", () => {
    const { service } = setup();
    const card = service.issue({ amount: 1000 });
    expect(() => service.redeem({ code: card.code, amount: 1001 })).toThrow();
  });

  test("adjust increases and decreases balance with ledger entries", () => {
    const { service } = setup();
    const card = service.issue({ amount: 5000 });
    const up = service.adjust(card.id, { amount: 1500, note: "compensation" });
    expect(up.card.balance).toBe(6500);
    expect(up.entry.kind).toBe("adjusted");
    const down = service.adjust(card.id, { amount: -2000 });
    expect(down.card.balance).toBe(4500);
    expect(() => service.adjust(card.id, { amount: -5000 })).toThrow();
  });

  test("summary returns ledger totals", () => {
    const { service } = setup();
    const card = service.issue({ amount: 10000 });
    service.redeem({ code: card.code, amount: 2000 });
    service.adjust(card.id, { amount: 500 });
    const summary = service.summary(card.id);
    expect(summary.totalRedeemed).toBe(2000);
    expect(summary.totalAdjusted).toBe(500);
    expect(summary.ledger.length).toBeGreaterThanOrEqual(3);
  });

  test("validateCode accepts and rejects", () => {
    const { service } = setup();
    const card = service.issue({ amount: 5000 });
    const ok = service.validateCode(card.code);
    expect(ok.valid).toBe(true);
    expect(ok.masked).toMatch(/^\*{4}-\*{4}-\*{4}-[A-Z2-9]{4}$/);
    expect(service.validateCode("BAD-CODE-XXXX-XXXX").valid).toBe(false);
  });

  test("list filters by status and email", () => {
    const { service } = setup();
    const a = service.issue({ amount: 5000, purchaserEmail: "a@x.com" });
    const b = service.issue({ amount: 5000, purchaserEmail: "b@x.com" });
    service.voidCard(b.id);
    expect(service.list({ status: "active" }).map((c) => c.id)).toContain(a.id);
    expect(service.list({ status: "voided" }).map((c) => c.id)).toContain(b.id);
    expect(service.list({ purchaserEmail: "a@x.com" })).toHaveLength(1);
  });

  test("transfer moves balance between cards", () => {
    const { service } = setup();
    const from = service.issue({ amount: 5000 });
    const to = service.issue({ amount: 2000 });
    const result = service.transfer({ fromCardId: from.id, toCode: to.code, amount: 1500 });
    expect(result.redeemed).toBe(1500);
    expect(result.remainingFrom).toBe(3500);
    expect(result.remainingTo).toBe(3500);
    expect(service.get(from.id).balance).toBe(3500);
    expect(service.get(to.id).balance).toBe(3500);
  });

  test("batch issue creates multiple cards", () => {
    const { service } = setup();
    const result = service.batchIssue({ count: 3, amount: 1000, purchaserEmail: "b@x.com" });
    expect(result.cards).toHaveLength(3);
    expect(result.totalIssued).toBe(3000);
    expect(result.cards.every((c) => c.balance === 1000)).toBe(true);
  });

  test("expire sweep marks expired active cards", () => {
    const clock = new ManualClock("2026-01-01T00:00:00Z");
    const platform = createPlatform(createDeps(), { clock });
    const service = new GiftCardService(platform);
    const card = service.issue({ amount: 5000, expiresAt: "2026-01-02T00:00:00Z" });
    clock.set("2026-01-03T00:00:00Z");
    const sweep = service.expireSweep();
    expect(sweep.count).toBe(1);
    expect(service.get(card.id).status).toBe("expired");
  });

  test("reconcile adjusts balance with entries", () => {
    const { service } = setup();
    const card = service.issue({ amount: 5000 });
    const result = service.reconcile({ cardId: card.id, adjustments: [{ kind: "adjusted", amount: -500, note: "correction" }] });
    expect(result.card.balance).toBe(4500);
    expect(result.totalAdjusted).toBe(-500);
  });

});
