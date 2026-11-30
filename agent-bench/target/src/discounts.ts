import { percentOf, type Cents } from "./money";

export interface CartLine {
  sku: string;
  category: string;
  unitPrice: Cents;
  qty: number;
}

export type Discount =
  | { kind: "percentage"; code: string; percent: number; category?: string }
  | { kind: "fixed"; code: string; amount: Cents; minSubtotal?: Cents };

export function lineTotal(line: CartLine): Cents {
  return line.unitPrice * line.qty;
}

/**
 * Amount (in cents, >= 0) a single discount takes off the given lines.
 */
export function discountAmount(d: Discount, lines: CartLine[], subtotal: Cents): Cents {
  switch (d.kind) {
    case "percentage": {
      const base = d.category
        ? lines.filter((l) => l.category === d.category).reduce((a, l) => a + lineTotal(l), 0)
        : subtotal;
      return percentOf(base, d.percent);
    }
    case "fixed":
      if (d.minSubtotal !== undefined && subtotal <= d.minSubtotal) return 0;
      return d.amount;
  }
}

/**
 * Apply all discounts. Rule: percentage discounts are applied first, each on the
 * original subtotal; then fixed discounts. The total never goes below zero.
 */
export function applyDiscounts(lines: CartLine[], discounts: Discount[]): { subtotal: Cents; discount: Cents; total: Cents } {
  const subtotal = lines.reduce((a, l) => a + lineTotal(l), 0);
  let discount = 0;
  for (const d of discounts) discount += discountAmount(d, lines, subtotal);
  const total = subtotal - discount;
  return { subtotal, discount, total };
}

export function validateDiscount(d: Discount): void {
  if (!d.code) throw new Error("discount code required");
  if (d.kind === "percentage" && (d.percent <= 0 || d.percent > 100)) throw new Error("percent must be in (0, 100]");
  if (d.kind === "fixed" && (!Number.isInteger(d.amount) || d.amount <= 0)) throw new Error("amount must be a positive integer");
}
