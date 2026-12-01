import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import type { Cents } from "../money";
import type { Platform } from "../platform/platform";

/** Time series data point for a SKU. */
export interface DemandPoint {
  sku: string;
  period: string; // "YYYY-MM" or "YYYY-Www"
  demand: number; // units
}

/** Forecast result. */
export interface ForecastResult {
  sku: string;
  period: string;
  forecast: number; // predicted units
  method: "moving_average" | "exponential_smoothing" | "seasonal";
  confidence: number; // 0-1
}

/** Seasonality index for a SKU. */
export interface SeasonalityIndex {
  sku: string;
  period: number; // month or week index (1-12 or 1-53)
  index: number; // multiplier (e.g. 1.2 means 20% above average)
}

/** Reorder point calculation. */
export interface ReorderPoint {
  sku: string;
  avgDemand: number;
  leadTimeDays: number;
  safetyStock: number;
  reorderPoint: number; // avgDemand * leadTimeDays + safetyStock
}

/** EOQ calculation. */
export interface EoqResult {
  sku: string;
  annualDemand: number;
  orderingCost: Cents;
  holdingCostPerUnit: Cents;
  eoq: number; // sqrt(2 * D * S / H)
}

/** Errors for the forecasting domain. */
export class ForecastingError extends DomainError {
  constructor(kind: "invalid" | "not_found" | "conflict" | "unauthorized" | "forbidden" | "rate_limited" | "too_large" | "unprocessable", message: string, issues: { path: string; message: string }[] = []) {
    super(kind, message, issues);
  }
}

export class ForecastingNotFoundError extends ForecastingError {
  constructor(sku: string) {
    super("not_found", `forecasting data not found for SKU: ${sku}`);
  }
}

export class ForecastingValidationError extends ForecastingError {
  constructor(issues: { path: string; message: string }[]) {
    super("invalid", "forecasting validation failed", issues);
  }
}

/** Service for demand forecasting and inventory planning. */
export class ForecastingService {
  private demandHistory = new Map<string, DemandPoint[]>(); // sku -> history
  private seasonality = new Map<string, SeasonalityIndex[]>(); // sku -> indices
  private ids = new IdSequence("fc");

  /** Record demand data point. */
  recordDemand(point: DemandPoint): void {
    const history = this.demandHistory.get(point.sku) ?? [];
    history.push(point);
    this.demandHistory.set(point.sku, history);
  }

  /** Get demand history for a SKU. */
  getHistory(sku: string): DemandPoint[] {
    return this.demandHistory.get(sku) ?? [];
  }

  /** Simple moving average forecast. */
  movingAverage(sku: string, window: number, periodsAhead: number = 1): ForecastResult[] {
    const history = this.getHistory(sku);
    if (history.length < window) {
      return [];
    }
    const results: ForecastResult[] = [];
    // compute moving average over the window
    for (let i = 0; i < periodsAhead; i++) {
      const start = Math.max(0, history.length - window - i);
      const windowSlice = history.slice(start, history.length - i);
      const avg = windowSlice.reduce((sum, p) => sum + p.demand, 0) / windowSlice.length;
      // derive next period label
      const lastPeriod = history[history.length - 1 - i]?.period ?? "2026-01";
      const nextPeriod = this.nextPeriod(lastPeriod);
      results.push({
        sku,
        period: nextPeriod,
        forecast: Math.round(avg),
        method: "moving_average",
        confidence: Math.min(1, windowSlice.length / window),
      });
    }
    return results;
  }

  /** Exponential smoothing forecast. */
  exponentialSmoothing(sku: string, alpha: number, periodsAhead: number = 1): ForecastResult[] {
    const history = this.getHistory(sku);
    if (history.length === 0) return [];
    // initialize with first value
    let smoothed = history[0].demand;
    for (let i = 1; i < history.length; i++) {
      smoothed = alpha * history[i].demand + (1 - alpha) * smoothed;
    }
    const results: ForecastResult[] = [];
    let lastPeriod = history[history.length - 1].period;
    for (let i = 0; i < periodsAhead; i++) {
      lastPeriod = this.nextPeriod(lastPeriod);
      results.push({
        sku,
        period: lastPeriod,
        forecast: Math.round(smoothed),
        method: "exponential_smoothing",
        confidence: Math.min(1, history.length / 12),
      });
    }
    return results;
  }

  /** Seasonal forecast using seasonality index. */
  seasonalForecast(sku: string, baseDemand: number, period: number): ForecastResult[] {
    const indices = this.seasonality.get(sku) ?? [];
    const idx = indices.find((i) => i.period === period);
    const index = idx?.index ?? 1.0;
    const forecast = Math.round(baseDemand * index);
    return [{
      sku,
      period: `P${period}`,
      forecast,
      method: "seasonal",
      confidence: idx ? 0.8 : 0.5,
    }];
  }

  /** Set seasonality index for a SKU. */
  setSeasonality(sku: string, indices: SeasonalityIndex[]): void {
    this.seasonality.set(sku, indices);
  }

  /** Get seasonality indices for a SKU. */
  getSeasonality(sku: string): SeasonalityIndex[] {
    return this.seasonality.get(sku) ?? [];
  }

  /** Calculate reorder point. */
  reorderPoint(sku: string, avgDemand: number, leadTimeDays: number, safetyStock: number): ReorderPoint {
    const rp = Math.round(avgDemand * leadTimeDays + safetyStock);
    return { sku, avgDemand, leadTimeDays, safetyStock, reorderPoint: rp };
  }

  /** Calculate Economic Order Quantity. */
  eoq(sku: string, annualDemand: number, orderingCost: Cents, holdingCostPerUnit: Cents): EoqResult {
    if (holdingCostPerUnit <= 0) {
      throw new ForecastingValidationError([{ path: "holdingCostPerUnit", message: "must be positive" }]);
    }
    const eoqVal = Math.sqrt((2 * annualDemand * orderingCost) / holdingCostPerUnit);
    return {
      sku,
      annualDemand,
      orderingCost,
      holdingCostPerUnit,
      eoq: Math.round(eoqVal),
    };
  }

  /** Helper: advance period string by one. */
  private nextPeriod(period: string): string {
    // supports "YYYY-MM" and "YYYY-Www"
    if (/^\d{4}-\d{2}$/.test(period)) {
      const [year, month] = period.split("-").map(Number);
      const nextMonth = month === 12 ? 1 : month + 1;
      const nextYear = month === 12 ? year + 1 : year;
      return `${nextYear}-${String(nextMonth).padStart(2, "0")}`;
    }
    if (/^\d{4}-W\d{2}$/.test(period)) {
      const match = period.match(/^(\d{4})-W(\d{2})$/);
      if (match) {
        let year = Number(match[1]);
        let week = Number(match[2]) + 1;
        if (week > 53) { week = 1; year += 1; }
        return `${year}-W${String(week).padStart(2, "0")}`;
      }
    }
    return period;
  }
}