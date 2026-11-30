import { describe, expect, test } from "bun:test";
import {
  PricingOpsService,
  type ScheduledPriceChange,
  type CompetitorSnapshot,
  type PricingPolicyRule,
} from "../../src/pricing-ops/pricing-ops-service";
import { DomainError } from "../../src/util/result";

describe("pricing-ops", () => {
  test("create scheduled price change", () => {
    const svc = new PricingOpsService();
    const change = svc.createPriceChange({
      sku: "SKU-1",
      newPrice: 1999,
      effectiveAt: new Date("2026-02-01T00:00:00Z"),
      reason: "Seasonal discount",
    });
    expect(change.id).toBeDefined();
    expect(change.sku).toBe("SKU-1");
    expect(change.newPrice).toBe(1999);
    expect(change.status).toBe("pending");
    expect(change.reason).toBe("Seasonal discount");
  });

  test("get pending price changes", () => {
    const svc = new PricingOpsService();
    svc.createPriceChange({ sku: "A", newPrice: 100, effectiveAt: new Date("2026-02-01T00:00:00Z"), reason: "reason A" });
    svc.createPriceChange({ sku: "B", newPrice: 200, effectiveAt: new Date("2026-02-01T00:00:00Z"), reason: "reason B" });
    const pending = svc.getPendingPriceChanges();
    expect(pending.length).toBe(2);
  });

  test("approve price change", () => {
    const svc = new PricingOpsService();
    const change = svc.createPriceChange({ sku: "SKU-2", newPrice: 1500, effectiveAt: new Date("2026-02-01T00:00:00Z"), reason: "Promo" });
    const approved = svc.approvePriceChange(change.id, "admin_1");
    expect(approved.status).toBe("approved");
    expect(approved.approvedBy).toBe("admin_1");
    expect(approved.approvedAt).toBeInstanceOf(Date);
  });

  test("reject price change", () => {
    const svc = new PricingOpsService();
    const change = svc.createPriceChange({ sku: "SKU-3", newPrice: 1500, effectiveAt: new Date("2026-02-01T00:00:00Z"), reason: "Bad idea" });
    const rejected = svc.rejectPriceChange(change.id, "Too aggressive");
    expect(rejected.status).toBe("rejected");
  });

  test("apply approved price change", () => {
    const svc = new PricingOpsService();
    const change = svc.createPriceChange({ sku: "SKU-4", newPrice: 1200, effectiveAt: new Date("2026-02-01T00:00:00Z"), reason: "Apply" });
    svc.approvePriceChange(change.id, "admin");
    const applied = svc.applyPriceChange(change.id);
    expect(applied.status).toBe("applied");
  });

  test("apply non-approved price change throws", () => {
    const svc = new PricingOpsService();
    const change = svc.createPriceChange({ sku: "SKU-5", newPrice: 1200, effectiveAt: new Date("2026-02-01T00:00:00Z"), reason: "Nope" });
    expect(() => svc.applyPriceChange(change.id)).toThrow();
  });

  test("getPriceChange returns undefined for missing", () => {
    const svc = new PricingOpsService();
    expect(svc.getPriceChange("nope")).toBeUndefined();
  });

  test("record and get competitor snapshots", () => {
    const svc = new PricingOpsService();
    svc.recordCompetitorSnapshot({ sku: "SKU-COMP", competitor: "amazon", price: 999 });
    svc.recordCompetitorSnapshot({ sku: "SKU-COMP", competitor: "walmart", price: 1099 });
    svc.recordCompetitorSnapshot({ sku: "SKU-OTHER", competitor: "amazon", price: 500 });
    const snaps = svc.getCompetitorSnapshots("SKU-COMP");
    expect(snaps.length).toBe(2);
    expect(snaps[0].competitor).toBe("amazon");
    expect(snaps[1].competitor).toBe("walmart");
  });

  test("set, get, and list active policies", () => {
    const svc = new PricingOpsService();
    const rule: PricingPolicyRule = {
      id: "rule-1",
      name: "Bulk discount",
      conditions: { minQty: 10 },
      actions: { type: "percentage", value: 10 },
      active: true,
    };
    svc.setPolicy(rule);
    expect(svc.getPolicy("rule-1")?.name).toBe("Bulk discount");
    const active = svc.getActivePolicies();
    expect(active.length).toBe(1);
  });

  test("inactive policy not in active list", () => {
    const svc = new PricingOpsService();
    svc.setPolicy({
      id: "rule-inactive",
      name: "Inactive",
      conditions: {},
      actions: { type: "fixed", value: 100 },
      active: false,
    });
    expect(svc.getActivePolicies().length).toBe(0);
  });

  test("applyPolicy percentage discount", () => {
    const svc = new PricingOpsService();
    svc.setPolicy({
      id: "pct-rule",
      name: "10% off",
      conditions: { minQty: 5 },
      actions: { type: "percentage", value: 10 },
      active: true,
    });
    // base 1000, 10% off = 900
    expect(svc.applyPolicy("SKU-X", 1000, 10)).toBe(900);
    // qty below threshold, no discount
    expect(svc.applyPolicy("SKU-X", 1000, 2)).toBe(1000);
  });

  test("applyPolicy fixed discount", () => {
    const svc = new PricingOpsService();
    svc.setPolicy({
      id: "fixed-rule",
      name: "$2 off",
      conditions: {},
      actions: { type: "fixed", value: 200 },
      active: true,
    });
    expect(svc.applyPolicy("SKU-Y", 1000)).toBe(800);
    // floor at 0
    expect(svc.applyPolicy("SKU-Y", 100)).toBe(0);
  });

  test("validatePriceChange catches bad input", () => {
    const svc = new PricingOpsService();
    const { ok, issues } = svc.validatePriceChange({
      sku: "",
      newPrice: -1,
      effectiveAt: new Date("2026-02-01T00:00:00Z"),
      expiresAt: new Date("2026-01-01T00:00:00Z"),
      reason: "x",
    });
    expect(ok).toBe(false);
    expect(issues.length).toBeGreaterThan(0);
  });

  test("validatePriceChange accepts good input", () => {
    const svc = new PricingOpsService();
    const { ok } = svc.validatePriceChange({
      sku: "SKU-OK",
      newPrice: 1500,
      effectiveAt: new Date("2026-02-01T00:00:00Z"),
      expiresAt: new Date("2026-03-01T00:00:00Z"),
      reason: "Valid reason",
    });
    expect(ok).toBe(true);
  });
});