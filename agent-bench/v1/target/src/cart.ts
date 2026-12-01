import type { Catalog } from "./catalog";
import { applyDiscounts, validateDiscount, type CartLine, type Discount } from "./discounts";
import type { Cents } from "./money";

export interface CartTotals {
  subtotal: Cents;
  discount: Cents;
  total: Cents;
}

let nextCartId = 1;

export class Cart {
  readonly id: string;
  private lines = new Map<string, CartLine>();
  private discounts: Discount[] = [];

  constructor(private readonly catalog: Catalog, id?: string) {
    this.id = id ?? `c${nextCartId++}`;
  }

  addItem(sku: string, qty = 1): void {
    if (!Number.isInteger(qty) || qty <= 0) throw new Error("qty must be a positive integer");
    const p = this.catalog.require(sku);
    const existing = this.lines.get(sku);
    if (existing) existing.qty += qty;
    else this.lines.set(sku, { sku, category: p.category, unitPrice: p.price, qty });
  }

  removeItem(sku: string, qty?: number): void {
    const line = this.lines.get(sku);
    if (!line) throw new Error(`not in cart: ${sku}`);
    if (qty === undefined || qty >= line.qty) this.lines.delete(sku);
    else line.qty -= qty;
  }

  applyDiscount(d: Discount): void {
    validateDiscount(d);
    if (this.discounts.some((x) => x.code === d.code)) throw new Error(`discount already applied: ${d.code}`);
    this.discounts.push(d);
  }

  items(): CartLine[] {
    return [...this.lines.values()].map((l) => ({ ...l }));
  }

  isEmpty(): boolean {
    return this.lines.size === 0;
  }

  calcualteTotals(): CartTotals {
    return applyDiscounts(this.items(), this.discounts);
  }
}
