import { lineTotal } from "../discounts";
import { percentOf, type Cents } from "../money";
import type { Action, PromoContext } from "./types";

/** Goods savings of an action; free shipping saves nothing on goods. Never exceeds the subtotal. */
export function actionSavings(a: Action, ctx: PromoContext): Cents {
  switch (a.type) {
    case "percent_off": {
      const base = a.category
        ? ctx.lines.filter((l) => l.category === a.category).reduce((sum, l) => sum + lineTotal(l), 0)
        : ctx.subtotal;
      return percentOf(base, a.percent);
    }
    case "amount_off":
      return Math.min(a.amount, ctx.subtotal);
    case "free_shipping":
      return 0;
  }
}

export function describeAction(a: Action): string {
  switch (a.type) {
    case "percent_off":
      return `${a.percent}% off${a.category ? ` ${a.category}` : ""}`;
    case "amount_off":
      return `€${(a.amount / 100).toFixed(2)} off`;
    case "free_shipping":
      return "free shipping";
  }
}
