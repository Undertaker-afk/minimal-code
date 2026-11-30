import { describe, expect, test } from "bun:test";
import { ForecastingService, type DemandPoint, type SeasonalityIndex } from "../../src/forecasting/forecasting-service";
import { DomainError } from "../../src/util/result";

describe("forecasting", () => {
  test("record and get history", () => {
    const svc = new ForecastingService();
    svc.recordDemand({ sku: "SKU-1", period: "2026-01", demand: 100 });
    svc.recordDemand({ sku: "SKU-1", period: "2026-02", demand: 120 });
    svc.recordDemand({ sku: "SKU-2", period: "2026-01", demand: 50 });
    const h1 = svc.getHistory("SKU-1");
    expect(h1.length).toBe(2);
    expect(h1[0].demand).toBe(100);
    expect(h1[1].demand).toBe(120);
    const h2 = svc.getHistory("SKU-2");
    expect(h2.length).toBe(1);
  });

  test("get history for unknown SKU returns empty", () => {
    const svc = new ForecastingService();
    expect(svc.getHistory("UNKNOWN")).toEqual([]);
  });

  test("moving average forecast", () => {
    const svc = new ForecastingService();
    for (let i = 1; i <= 6; i++) {
      svc.recordDemand({ sku: "SKU-A", period: `2026-0${i}`, demand: 100 + i * 10 });
    }
    // window=3, last 3 are 140,150,160 -> avg 150
    const results = svc.movingAverage("SKU-A", 3, 1);
    expect(results.length).toBe(1);
    expect(results[0].sku).toBe("SKU-A");
    expect(results[0].method).toBe("moving_average");
    expect(results[0].forecast).toBe(150);
  });

  test("moving average returns empty when insufficient history", () => {
    const svc = new ForecastingService();
    svc.recordDemand({ sku: "SKU-B", period: "2026-01", demand: 100 });
    expect(svc.movingAverage("SKU-B", 3, 1)).toEqual([]);
  });

  test("exponential smoothing forecast", () => {
    const svc = new ForecastingService();
    svc.recordDemand({ sku: "SKU-C", period: "2026-01", demand: 100 });
    svc.recordDemand({ sku: "SKU-C", period: "2026-02", demand: 120 });
    svc.recordDemand({ sku: "SKU-C", period: "2026-03", demand: 110 });
    const results = svc.exponentialSmoothing("SKU-C", 0.5, 1);
    expect(results.length).toBe(1);
    expect(results[0].method).toBe("exponential_smoothing");
    expect(results[0].forecast).toBeGreaterThan(0);
  });

  test("exponential smoothing returns empty for unknown SKU", () => {
    const svc = new ForecastingService();
    expect(svc.exponentialSmoothing("NOPE", 0.5, 1)).toEqual([]);
  });

  test("seasonal forecast", () => {
    const svc = new ForecastingService();
    svc.setSeasonality("SKU-D", [
      { sku: "SKU-D", period: 1, index: 1.2 },
      { sku: "SKU-D", period: 2, index: 0.8 },
    ]);
    const results = svc.seasonalForecast("SKU-D", 100, 1);
    expect(results.length).toBe(1);
    expect(results[0].forecast).toBe(120);
    expect(results[0].method).toBe("seasonal");
  });

  test("seasonal forecast defaults to index 1.0 when no index", () => {
    const svc = new ForecastingService();
    const results = svc.seasonalForecast("SKU-E", 100, 5);
    expect(results[0].forecast).toBe(100);
    expect(results[0].confidence).toBe(0.5);
  });

  test("set and get seasonality", () => {
    const svc = new ForecastingService();
    const indices: SeasonalityIndex[] = [
      { sku: "SKU-F", period: 1, index: 1.1 },
      { sku: "SKU-F", period: 2, index: 0.9 },
    ];
    svc.setSeasonality("SKU-F", indices);
    const got = svc.getSeasonality("SKU-F");
    expect(got.length).toBe(2);
    expect(got[0].index).toBe(1.1);
  });

  test("reorder point calculation", () => {
    const svc = new ForecastingService();
    const rp = svc.reorderPoint("SKU-G", 10, 5, 20);
    // 10 * 5 + 20 = 70
    expect(rp.sku).toBe("SKU-G");
    expect(rp.reorderPoint).toBe(70);
    expect(rp.avgDemand).toBe(10);
    expect(rp.leadTimeDays).toBe(5);
    expect(rp.safetyStock).toBe(20);
  });

  test("EOQ calculation", () => {
    const svc = new ForecastingService();
    // EOQ = sqrt(2 * D * S / H) = sqrt(2 * 1000 * 5000 / 200) = sqrt(50000) ≈ 223.6 -> 224
    const result = svc.eoq("SKU-H", 1000, 5000, 200);
    expect(result.sku).toBe("SKU-H");
    expect(result.annualDemand).toBe(1000);
    expect(result.orderingCost).toBe(5000);
    expect(result.holdingCostPerUnit).toBe(200);
    expect(result.eoq).toBe(224);
  });

  test("EOQ throws on non-positive holding cost", () => {
    const svc = new ForecastingService();
    expect(() => svc.eoq("SKU-I", 1000, 5000, 0)).toThrow();
  });
});