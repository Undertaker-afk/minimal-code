import { isWithinSchedule } from "./schedule";
import type { Condition, PromoContext } from "./types";

export function evaluateCondition(c: Condition | undefined, ctx: PromoContext): boolean {
  if (!c) return true;
  switch (c.type) {
    case "min_subtotal":
      return ctx.subtotal >= c.amount;
    case "category_in_cart":
      return ctx.lines.some((l) => l.category === c.category);
    case "sku_qty":
      return ctx.lines.filter((l) => l.sku === c.sku).reduce((n, l) => n + l.qty, 0) >= c.minQty;
    case "customer_segment":
      return ctx.segment === c.segment;
    case "first_order":
      return ctx.customerId !== undefined && ctx.orderCount === 0;
    case "schedule":
      return isWithinSchedule(c.schedule, ctx.now);
    case "all":
      return c.conditions.every((x) => evaluateCondition(x, ctx));
    case "any":
      return c.conditions.some((x) => evaluateCondition(x, ctx));
    case "not":
      return !evaluateCondition(c.condition, ctx);
  }
}

/** Subtotal thresholds that gate a condition directly (top level or inside `all`). */
export function subtotalThresholds(c: Condition | undefined): number[] {
  if (!c) return [];
  if (c.type === "min_subtotal") return [c.amount];
  if (c.type === "all") return c.conditions.flatMap(subtotalThresholds);
  return [];
}
