import { describe, expect, test } from "bun:test";
import { ManualClock } from "../../src/util/clock";
import { createPlatform } from "../../src/platform/platform";
import { PosService, type PosShift, type PosSale, type DrawerState, type DrawerCount, type PosSaleItem } from "../../src/pos/pos-service";
import { IdSequence } from "../../src/util/ids";

describe("pos", () => {
  test("open shift", () => {
    const pos = new PosService();
    const shift = pos.openShift(1000); // $10.00 start
    expect(shift.id).toBeDefined();
    expect(shift.startedAt).toBeInstanceOf(Date);
    expect(shift.drawer.startAmount).toBe(1000);
    expect(shift.salesTotal).toBe(0);
  });

  test("close shift with no active shift throws", () => {
    const pos = new PosService();
    try {
      pos.closeShift();
      expect(true).toBe(false); // should have thrown
    } catch (e: any) {
      expect(e.kind).toBe("not_found");
    }
  });

  test("close shift accumulates sales", () => {
    const pos = new PosService();
    const shift = pos.openShift(2000);
    pos.addSale(shift.id, [{ sku: "SKU-1", name: "Item 1", qty: 2, unitPrice: 500, total: 1000 }], 1000, 80, 0, 1080, 1200);
    pos.addSale(shift.id, [{ sku: "SKU-2", name: "Item 2", qty: 1, unitPrice: 1000, total: 1000 }], 1000, 80, 0, 1080, 1200);
    const { shift: closedShift, drawerCount } = pos.closeShift();
    expect(closedShift.salesTotal).toBe(2160);
    expect(drawerCount.startAmount).toBe(2000);
    expect(drawerCount.variance).toBe(0);
    expect(drawerCount.overage).toBe(false);
  });

  test("set drawer end amount and record variance", () => {
    const pos = new PosService();
    const shift = pos.openShift(5000);
    pos.setDrawerEndAmount(5200);
    const { drawerCount } = pos.closeShift();
    expect(drawerCount.endAmount).toBe(5200);
    expect(drawerCount.variance).toBe(200); // 5200 - 5000
    expect(drawerCount.overage).toBe(true);
  });

  test("recordVariance adds to drawer variances", () => {
    const pos = new PosService();
    const shift = pos.openShift(3000);
    pos.recordVariance(-50);
    pos.recordVariance(30);
    pos.setDrawerEndAmount(3000);
    const { drawerCount } = pos.closeShift();
    // expected = start + variances = 3000 + (-50+30) = 2980
    // variance = endAmount - expected = 3000 - 2980 = 20
    expect(drawerCount.variance).toBe(20);
    expect(drawerCount.overage).toBe(true);
  });

  test("getShift retrieves shift", () => {
    const pos = new PosService();
    const shift = pos.openShift(1000);
    const retrieved = pos.getShift(shift.id);
    expect(retrieved.id).toBe(shift.id);
    expect(retrieved.startedAt).toEqual(shift.startedAt);
  });

  test("listShifts lists opened shifts", () => {
    const pos = new PosService();
    const s1 = pos.openShift(1000);
    const s2 = pos.openShift(2000);
    const all = pos.listShifts();
    expect(all.length).toBe(2);
    expect(all).toContain(s1);
    expect(all).toContain(s2);
  });

  test("customerSales filters by customerId", () => {
    const pos = new PosService();
    const s1 = pos.openShift(1000);
    pos.addSale(s1.id, [], 0, 0, 0, 0, 0); // no customerId
    const s2 = pos.openShift(2000);
    const saleWithCustomer = pos.addSale(s2.id, [], 100, 10, 0, 110, 110);
    saleWithCustomer.customerId = "cus_123"; // @ts-ignore
    const all = pos.customerSales("cus_123");
    expect(all.length).toBe(1);
    expect(all[0].id).toBeDefined();
  });

  test("salesInRange returns empty when no sales", () => {
    const pos = new PosService();
    const from = new Date("2026-01-01");
    const to = new Date("2026-12-31");
    const sales = pos.salesInRange(from, to);
    expect(sales).toEqual([]);
  });
});