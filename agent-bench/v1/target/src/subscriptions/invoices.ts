import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import type { Plan, Subscription } from "./types";

export type InvoiceStatus = "draft" | "open" | "paid" | "void" | "uncollectible";

export interface InvoiceLine {
  id: string;
  description: string;
  quantity: number;
  unitPrice: Cents;
  amount: Cents;
  periodStart?: string;
  periodEnd?: string;
}

export interface RichInvoice {
  id: string;
  subscriptionId: string;
  customerId: string;
  status: InvoiceStatus;
  currency: "EUR";
  lines: InvoiceLine[];
  subtotal: Cents;
  tax: Cents;
  total: Cents;
  amountPaid: Cents;
  amountDue: Cents;
  issuedAt: string;
  dueAt?: string;
  paidAt?: string;
  voidedAt?: string;
  attemptCount: number;
  lastAttemptAt?: string;
  nextAttemptAt?: string;
}

export class InvoiceBook {
  private readonly invoices = new Map<string, RichInvoice>();
  private readonly ids = new IdSequence("inv");
  private readonly lineIds = new IdSequence("invl");

  createDraft(sub: Subscription, plan: Plan, at: string, dueAt?: string): RichInvoice {
    const amount = (plan.price * sub.quantity) as Cents;
    const line: InvoiceLine = {
      id: this.lineIds.take(),
      description: `${plan.name} (${plan.interval})`,
      quantity: sub.quantity,
      unitPrice: plan.price,
      amount,
      periodStart: sub.currentPeriodStart,
      periodEnd: sub.currentPeriodEnd,
    };
    const inv: RichInvoice = {
      id: this.ids.take(),
      subscriptionId: sub.id,
      customerId: sub.customerId,
      status: "draft",
      currency: "EUR",
      lines: [line],
      subtotal: amount,
      tax: 0 as Cents,
      total: amount,
      amountPaid: 0 as Cents,
      amountDue: amount,
      issuedAt: at,
      dueAt,
      attemptCount: 0,
    };
    this.invoices.set(inv.id, inv);
    return { ...inv, lines: inv.lines.map((l) => ({ ...l })) };
  }

  get(id: string): RichInvoice {
    const inv = this.invoices.get(id);
    if (!inv) throw DomainError.notFound("invoice", id);
    return clone(inv);
  }

  listForSubscription(subscriptionId: string): RichInvoice[] {
    return [...this.invoices.values()]
      .filter((i) => i.subscriptionId === subscriptionId)
      .map(clone)
      .sort((a, b) => a.issuedAt.localeCompare(b.issuedAt));
  }

  listForCustomer(customerId: string): RichInvoice[] {
    return [...this.invoices.values()]
      .filter((i) => i.customerId === customerId)
      .map(clone)
      .sort((a, b) => b.issuedAt.localeCompare(a.issuedAt));
  }

  finalize(id: string, at: string): RichInvoice {
    const inv = this.mustGet(id);
    if (inv.status !== "draft") throw DomainError.conflict(`invoice ${id} is not draft`);
    inv.status = "open";
    inv.issuedAt = at;
    return clone(inv);
  }

  markPaid(id: string, at: string, amount?: Cents): RichInvoice {
    const inv = this.mustGet(id);
    if (inv.status === "void") throw DomainError.conflict(`invoice ${id} is void`);
    if (inv.status === "paid") return clone(inv);
    const paid = amount === undefined ? inv.amountDue : assertCents(amount, "amount");
    if (paid < 0) throw DomainError.invalid("amount must be >= 0");
    inv.amountPaid = (inv.amountPaid + paid) as Cents;
    inv.amountDue = Math.max(0, inv.total - inv.amountPaid) as Cents;
    inv.attemptCount++;
    inv.lastAttemptAt = at;
    if (inv.amountDue === 0) {
      inv.status = "paid";
      inv.paidAt = at;
    } else {
      inv.status = "open";
    }
    return clone(inv);
  }

  void(id: string, at: string): RichInvoice {
    const inv = this.mustGet(id);
    if (inv.status === "paid") throw DomainError.conflict(`invoice ${id} is already paid`);
    inv.status = "void";
    inv.voidedAt = at;
    inv.amountDue = 0 as Cents;
    return clone(inv);
  }

  markUncollectible(id: string, at: string): RichInvoice {
    const inv = this.mustGet(id);
    if (inv.status === "paid") throw DomainError.conflict(`invoice ${id} is already paid`);
    inv.status = "uncollectible";
    inv.lastAttemptAt = at;
    return clone(inv);
  }

  recordAttempt(id: string, at: string, nextAttemptAt?: string): RichInvoice {
    const inv = this.mustGet(id);
    inv.attemptCount++;
    inv.lastAttemptAt = at;
    inv.nextAttemptAt = nextAttemptAt;
    return clone(inv);
  }

  totalPaidForCustomer(customerId: string): Cents {
    return this.listForCustomer(customerId)
      .filter((i) => i.status === "paid")
      .reduce((s, i) => s + i.total, 0) as Cents;
  }

  totalOutstandingForCustomer(customerId: string): Cents {
    return this.listForCustomer(customerId)
      .filter((i) => i.status === "open")
      .reduce((s, i) => s + i.amountDue, 0) as Cents;
  }

  private mustGet(id: string): RichInvoice {
    const inv = this.invoices.get(id);
    if (!inv) throw DomainError.notFound("invoice", id);
    return inv;
  }
}

function clone(inv: RichInvoice): RichInvoice {
  return { ...inv, lines: inv.lines.map((l) => ({ ...l })) };
}
