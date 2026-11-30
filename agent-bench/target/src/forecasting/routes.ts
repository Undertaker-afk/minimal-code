import { readBody } from "../http/body";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { int, number, string, object, withDefault, array } from "../util/schema";
import type { RouteContext } from "../http/context";
import type { DemandPoint, ForecastResult, SeasonalityIndex, ReorderPoint, EoqResult, ForecastingService } from "./forecasting-service";

const skuSchema = string({ min: 1, max: 40 });
const periodSchema = string({ min: 4, max: 10 }); // "YYYY-MM" or "YYYY-Www"
const demandSchema = int({ min: 0, max: 1_000_000 });

/** Body: record a demand data point. */
const recordDemandSchema = object({
  sku: skuSchema,
  period: periodSchema,
  demand: demandSchema,
});

/** Body: batch record demand. */
const batchDemandSchema = object({
  points: array(recordDemandSchema, { max: 500 }),
});

/** Body: moving average params. */
const movingAverageSchema = object({
  sku: skuSchema,
  window: int({ min: 1, max: 52 }),
  periodsAhead: withDefault(int({ min: 1, max: 24 }), 1),
});

/** Body: exponential smoothing params. */
const exponentialSmoothingSchema = object({
  sku: skuSchema,
  alpha: number({ min: 0.01, max: 1 }),
  periodsAhead: withDefault(int({ min: 1, max: 24 }), 1),
});

/** Body: seasonal forecast params. */
const seasonalForecastSchema = object({
  sku: skuSchema,
  baseDemand: int({ min: 0, max: 1_000_000 }),
  period: int({ min: 1, max: 53 }),
});

/** Body: set seasonality indices. */
const setSeasonalitySchema = object({
  sku: skuSchema,
  indices: array(object({
    sku: skuSchema,
    period: int({ min: 1, max: 53 }),
    index: number({ min: 0.01, max: 10 }),
  }), { max: 53 }),
});

/** Body: reorder point params. */
const reorderPointSchema = object({
  sku: skuSchema,
  avgDemand: number({ min: 0, max: 1_000_000 }),
  leadTimeDays: number({ min: 0, max: 365 }),
  safetyStock: number({ min: 0, max: 1_000_000 }),
});

/** Body: EOQ params. */
const eoqSchema = object({
  sku: skuSchema,
  annualDemand: int({ min: 1, max: 100_000_000 }),
  orderingCost: int({ min: 1 }),
  holdingCostPerUnit: int({ min: 1 }),
});

export function registerForecastingRoutes(router: Router, forecast: ForecastingService, p: Platform): void {
  // POST /api/forecasting/demand - record a demand point
  router.post("/api/forecasting/demand", async (ctx) => {
    const body = await readBody(ctx, recordDemandSchema);
    forecast.recordDemand(body);
    return json({ ok: true }, 201);
  });

  // POST /api/forecasting/demand/batch - batch record demand
  router.post("/api/forecasting/demand/batch", async (ctx) => {
    const body = await readBody(ctx, batchDemandSchema);
    for (const point of body.points) forecast.recordDemand(point);
    return json({ ok: true, count: body.points.length }, 201);
  });

  // GET /api/forecasting/demand/:sku - get demand history
  router.get("/api/forecasting/demand/:sku", async (ctx) => {
    const sku = ctx.params.sku;
    return json(forecast.getHistory(sku));
  });

  // POST /api/forecasting/moving-average - moving average forecast
  router.post("/api/forecasting/moving-average", async (ctx) => {
    const body = await readBody(ctx, movingAverageSchema);
    const results = forecast.movingAverage(body.sku, body.window, body.periodsAhead);
    return json(results);
  });

  // POST /api/forecasting/exponential-smoothing - exponential smoothing forecast
  router.post("/api/forecasting/exponential-smoothing", async (ctx) => {
    const body = await readBody(ctx, exponentialSmoothingSchema);
    const results = forecast.exponentialSmoothing(body.sku, body.alpha, body.periodsAhead);
    return json(results);
  });

  // POST /api/forecasting/seasonal - seasonal forecast
  router.post("/api/forecasting/seasonal", async (ctx) => {
    const body = await readBody(ctx, seasonalForecastSchema);
    const results = forecast.seasonalForecast(body.sku, body.baseDemand, body.period);
    return json(results);
  });

  // POST /api/forecasting/seasonality - set seasonality indices
  router.post("/api/forecasting/seasonality", async (ctx) => {
    const body = await readBody(ctx, setSeasonalitySchema);
    forecast.setSeasonality(body.sku, body.indices);
    return json({ ok: true });
  });

  // GET /api/forecasting/seasonality/:sku - get seasonality indices
  router.get("/api/forecasting/seasonality/:sku", async (ctx) => {
    return json(forecast.getSeasonality(ctx.params.sku));
  });

  // POST /api/forecasting/reorder-point - calculate reorder point
  router.post("/api/forecasting/reorder-point", async (ctx) => {
    const body = await readBody(ctx, reorderPointSchema);
    const result = forecast.reorderPoint(body.sku, body.avgDemand, body.leadTimeDays, body.safetyStock);
    return json(result);
  });

  // POST /api/forecasting/eoq - calculate EOQ
  router.post("/api/forecasting/eoq", async (ctx) => {
    const body = await readBody(ctx, eoqSchema);
    const result = forecast.eoq(body.sku, body.annualDemand, body.orderingCost, body.holdingCostPerUnit);
    return json(result);
  });
}