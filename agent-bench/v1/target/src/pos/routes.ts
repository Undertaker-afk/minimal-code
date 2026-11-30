import { readBody } from "../http/body";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { RouteContext } from "../http/context";
import { int, optional, string, object, withDefault, array } from "../util/schema";
import type { DomainError } from "../util/result";
import type { PosSale, PosShift, DrawerCount, PosService } from "./pos-service";

const posShiftIdSchema = string({ min: 1, max: 32 });
const skuSchema = string({ min: 1, max: 40 });
const qtySchema = int({ min: 1, max: 999 });
const centsSchema = int({ min: 0 });

/** Body: open a new POS shift. */
const openShiftSchema = object({
  startAmount: centsSchema,
  notes: optional(string({ min: 0, max: 200 })),
});

/** Body: add a sale to the active shift. */
const addSaleSchema = object({
  items: array(object({
    sku: skuSchema,
    name: string({ min: 1, max: 128 }),
    qty: qtySchema,
    unitPrice: centsSchema,
    total: centsSchema,
  }), { max: 100 }),
  subtotal: centsSchema,
  tax: centsSchema,
  discount: withDefault(centsSchema, 0),
  total: centsSchema,
  paymentReceived: centsSchema,
});

/** Body: close the active shift. */
const closeShiftSchema = object({});

/** Body: set drawer end amount. */
const setDrawerEndSchema = object({
  endAmount: centsSchema,
});

/** Body: record a drawer variance. */
const recordVarianceSchema = object({
  variance: centsSchema,
});

/** Body: filter sales by customer. */
const customerIdSchema = string({ min: 1, max: 64 });

/** Body: filter sales by date range. */
const dateRangeSchema = object({
  from: string({ pattern: /^\d{4}-\d{2}-\d{2}$/ }),
  to: string({ pattern: /^\d{4}-\d{2}-\d{2}$/ }),
});

export function registerPosRoutes(router: Router, pos: PosService, p: Platform): void {
  // POST /api/pos/shifts/open - open a new shift
  router.post("/api/pos/shifts/open", async (ctx) => {
    const body = await readBody(ctx, openShiftSchema);
    const shift = pos.openShift(body.startAmount, body.notes);
    return json(shift, 201);
  });

  // POST /api/pos/shifts/close - close the active shift
  router.post("/api/pos/shifts/close", async (ctx) => {
    const { shift, drawerCount } = pos.closeShift();
    return json({ shift, drawerCount });
  });

  // POST /api/pos/shifts/:id/sale - add a sale to a shift
  router.post("/api/pos/shifts/:id/sale", async (ctx) => {
    const body = await readBody(ctx, addSaleSchema);
    const sale = pos.addSale(ctx.params.id, body.items, body.subtotal, body.tax, body.discount, body.total, body.paymentReceived);
    return json(sale, 201);
  });

  // GET /api/pos/shifts/:id - get a shift
  router.get("/api/pos/shifts/:id", async (ctx) => {
    const shift = pos.getShift(ctx.params.id);
    return json(shift);
  });

  // GET /api/pos/shifts - list all shifts
  router.get("/api/pos/shifts", async (ctx) => {
    return json(pos.listShifts());
  });

  // PUT /api/pos/shifts/:id/drawer/end - set drawer end amount
  router.put("/api/pos/shifts/:id/drawer/end", async (ctx) => {
    const body = await readBody(ctx, setDrawerEndSchema);
    pos.setDrawerEndAmount(body.endAmount);
    return json({ ok: true });
  });

  // POST /api/pos/shifts/:id/variance - record a drawer variance
  router.post("/api/pos/shifts/:id/variance", async (ctx) => {
    const body = await readBody(ctx, recordVarianceSchema);
    pos.recordVariance(body.variance);
    return json({ ok: true });
  });

  // GET /api/pos/shifts/:id/drawer/count - get drawer count
  router.get("/api/pos/shifts/:id/drawer/count", async (ctx) => {
    const count = pos.getDrawer(ctx.params.id);
    const expected = count.startAmount + count.variances.reduce((a, b) => a + b, 0);
    const overage = count.endAmount !== undefined && count.endAmount > expected;
    const variance = count.endAmount !== undefined ? count.endAmount - expected : 0;
    return json({
      shiftId: ctx.params.id,
      startAmount: count.startAmount,
      endAmount: count.endAmount ?? count.startAmount,
      variance,
      overage,
    });
  });

  // GET /api/pos/shifts/:id/sales - get sales in this shift
  router.get("/api/pos/shifts/:id/sales", async (ctx) => {
    const shift = pos.getShift(ctx.params.id);
    // return sales associated with this shift
    return json(pos.getShiftSales(ctx.params.id));
  });

  // GET /api/pos/customers/:id/sales - get customer's sales
  router.get("/api/pos/customers/:id/sales", async (ctx) => {
    const sales = pos.customerSales(ctx.params.id);
    return json(sales);
  });

  // GET /api/pos/sales/range - get sales in date range
  router.get("/api/pos/sales/range", async (ctx) => {
    const fromStr = ctx.query.get("from") ?? "";
    const toStr = ctx.query.get("to") ?? "";
    const from = new Date(fromStr);
    const to = new Date(toStr);
    if (Number.isNaN(from.getTime()) || Number.isNaN(to.getTime())) {
      throw new Error("invalid date range");
    }
    const sales = pos.salesInRange(from, to);
    return json(sales);
  });
}