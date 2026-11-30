import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createPlatform } from "../../src/platform/platform";
import { ManualClock } from "../../src/util/clock";
import { LoyaltyService } from "../../src/loyalty/service";

function setup() {
  const clock = new ManualClock("2026-01-05T09:00:00Z");
  const platform = createPlatform(createDeps(), { clock });
  const service = new LoyaltyService(platform);
  return { clock, platform, service };
}

describe("loyalty", () => {
  test("enroll creates a bronze account", () => {
    const { service } = setup();
    const account = service.enroll("cust_1", "u@test.com");
    expect(account.id).toMatch(/^loy_/);
    expect(account.customerId).toBe("cust_1");
    expect(account.tier).toBe("bronze");
    expect(account.pointsBalance).toBe(0);
    expect(account.email).toBe("u@test.com");
  });

  test("earn awards points and updates balance", () => {
    const { service } = setup();
    service.enroll("cust_1");
    const result = service.earn({
      customerId: "cust_1",
      orderId: "ord_1",
      lines: [{ sku: "SKU1", category: "tea", unitPrice: 2500, qty: 4 }],
    });
    expect(result.earned).toBeGreaterThan(0);
    expect(result.account!.pointsBalance).toBe(result.earned);
    expect(result.account!.lifetimeEarned).toBe(result.earned);
    expect(result.entries!.length).toBeGreaterThan(0);
  });

  test("burn deducts points and returns discount", () => {
    const { service } = setup();
    service.enroll("cust_1");
    service.earn({
      customerId: "cust_1",
      orderId: "ord_1",
      lines: [{ sku: "SKU1", category: "tea", unitPrice: 20000, qty: 1 }],
    });
    const before = service.getByCustomer("cust_1").pointsBalance;
    const result = service.burn({ customerId: "cust_1", points: 100 });
    expect(result.pointsBurned).toBe(100);
    expect(result.discount).toBe(100);
    expect(result.account!.pointsBalance).toBe(before - 100);
  });

  test("burn rejects insufficient points", () => {
    const { service } = setup();
    service.enroll("cust_1");
    expect(() => service.burn({ customerId: "cust_1", points: 100 })).toThrow();
  });

  test("summary reports next tier info", () => {
    const { service } = setup();
    service.enroll("cust_1");
    const summary = service.summary("cust_1");
    expect(summary.account.tier).toBe("bronze");
    expect(summary.nextTier).toBe("silver");
    expect(summary.pointsToNextTier).toBe(1000);
  });

  test("adjust can add and remove points", () => {
    const { service } = setup();
    service.enroll("cust_1");
    const afterAdd = service.adjust("cust_1", 500, "adjustment", "bonus");
    expect(afterAdd.pointsBalance).toBe(500);
    const afterSub = service.adjust("cust_1", -200, "adjustment", "correction");
    expect(afterSub.pointsBalance).toBe(300);
  });

  test("campaigns can be created and listed", () => {
    const { service } = setup();
    const campaign = service.createCampaign({
      name: "Double Tea",
      kind: "multiplier",
      multiplier: 2,
      bonusPoints: 0,
      minSubtotal: 0,
      startsAt: "2026-01-01T00:00:00Z",
      endsAt: "2026-12-31T00:00:00Z",
      active: true,
    });
    expect(campaign.id).toMatch(/^camp_/);
    expect(service.listCampaigns()).toHaveLength(1);
  });

  test("earn applies active multiplier campaign bonus", () => {
    const { service } = setup();
    service.enroll("cust_1");
    service.createCampaign({
      name: "Bonus",
      kind: "flat_bonus",
      multiplier: 1,
      bonusPoints: 50,
      minSubtotal: 0,
      startsAt: "2026-01-01T00:00:00Z",
      endsAt: "2026-12-31T00:00:00Z",
      active: true,
    });
    const result = service.earn({
      customerId: "cust_1",
      orderId: "ord_1",
      lines: [{ sku: "A", category: "tea", unitPrice: 5000, qty: 1 }],
    });
    // base earn (50 points for 50 EUR) + 50 bonus
    expect(result.earned).toBeGreaterThanOrEqual(100);
  });

  test("tier progresses when qualifying points cross threshold", () => {
    const { service } = setup();
    service.enroll("cust_1");
    service.adjust("cust_1", 1200, "adjustment", "seed");
    const account = service.getByCustomer("cust_1");
    expect(account.tier).toBe("silver");
  });
});
