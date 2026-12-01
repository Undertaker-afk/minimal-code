import type { Cents } from "../money";
import { addDays, isoDay } from "../util/dates";
import { formatMinor } from "./currency";

export const INVOICE_TERMS_DAYS = 14;

export interface InvoiceItem {
  description: string;
  amount: Cents;
}

/** A payable-on-account invoice. Refunds are booked as credit notes against it. */
export class Invoice {
  readonly items: InvoiceItem[] = [];
  readonly credits: InvoiceItem[] = [];

  constructor(
    readonly number: string,
    readonly orderId: string,
    readonly issuedAt: Date,
    readonly dueDate: string,
  ) {}

  addItem(description: string, amount: Cents): this {
    this.items.push({ description, amount });
    return this;
  }

  addCredit(description: string, amount: Cents): this {
    this.credits.push({ description, amount });
    return this;
  }

  /** Amount the customer owes: items minus credit notes, never negative. */
  calculateTotal(): Cents {
    const sum = (xs: InvoiceItem[]) => xs.reduce((a, x) => a + x.amount, 0);
    return Math.max(0, sum(this.items) - sum(this.credits));
  }

  isOverdue(now: Date): boolean {
    return isoDay(now) > this.dueDate && this.calculateTotal() > 0;
  }

  toJSON() {
    const total = this.calculateTotal();
    return {
      number: this.number,
      orderId: this.orderId,
      issuedAt: this.issuedAt.toISOString(),
      dueDate: this.dueDate,
      items: this.items,
      credits: this.credits,
      total,
      totalFormatted: formatMinor(total),
    };
  }
}

/** Issues invoices with gapless yearly numbers: INV-2026-000001. */
export class InvoiceBook {
  private counters = new Map<number, number>();
  private byOrder = new Map<string, Invoice>();

  issue(orderId: string, now: Date): Invoice {
    const year = now.getUTCFullYear();
    const seq = (this.counters.get(year) ?? 0) + 1;
    this.counters.set(year, seq);
    const number = `INV-${year}-${String(seq).padStart(6, "0")}`;
    const invoice = new Invoice(number, orderId, now, isoDay(addDays(now, INVOICE_TERMS_DAYS)));
    this.byOrder.set(orderId, invoice);
    return invoice;
  }

  forOrder(orderId: string): Invoice | undefined {
    return this.byOrder.get(orderId);
  }
}
