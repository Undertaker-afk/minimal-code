import type { Cents } from "../money";
import { nowIso, type Platform } from "../platform/platform";
import type { DateRange } from "../util/dates";
import { IdSequence } from "../util/ids";
import { KeyedMutex } from "../util/mutex";
import { DomainError } from "../util/result";
import type { Invoice, InvoiceBook } from "./invoice";
import type { ChargeOutcome, PaymentProvider } from "./provider";
import { planRefund, RefundLedger } from "./refunds";
import { assertTransition } from "./state-machine";
import type { CardInput, IntentStatus, PaymentIntent, PaymentMethod, Refund } from "./types";

export interface PaymentServiceDeps {
  platform: Platform;
  amountDue: (orderId: string) => Cents | undefined;
  providers: Record<PaymentMethod, PaymentProvider>;
  invoices: InvoiceBook;
}

/** Statuses that block opening another intent for the same order. */
const BLOCKING: ReadonlySet<IntentStatus> = new Set(["processing", "succeeded", "partially_refunded", "refunded"]);

export class PaymentService {
  private readonly ids = new IdSequence("pi");
  private readonly intents = new Map<string, PaymentIntent>();
  /** Confirm, refund and webhook updates of one intent never interleave. */
  private readonly locks = new KeyedMutex<string>();
  private readonly refunds = new RefundLedger();

  constructor(private readonly d: PaymentServiceDeps) {}

  create(orderId: string, method: PaymentMethod): PaymentIntent {
    const amount = this.d.amountDue(orderId);
    if (amount === undefined) throw DomainError.notFound("order", orderId);
    if (amount <= 0) throw DomainError.conflict(`order ${orderId} has nothing to pay`);
    const existing = this.all().find((i) => i.orderId === orderId && BLOCKING.has(i.status));
    if (existing) throw DomainError.conflict(`order ${orderId} already has payment ${existing.id} (${existing.status})`);
    const intent: PaymentIntent = {
      id: this.ids.take(), orderId, amount, currency: "EUR", method,
      status: "requires_confirmation", createdAt: nowIso(this.d.platform), refunded: 0,
    };
    this.intents.set(intent.id, intent);
    return { ...intent };
  }

  confirm(id: string, card?: CardInput): Promise<PaymentIntent> {
    return this.locks.run(id, async () => {
      const intent = this.require(id);
      assertTransition(intent.status, "processing");
      const outcome = await this.d.providers[intent.method].charge({ intent: { ...intent }, card, now: this.d.platform.clock.now() });
      intent.status = "processing";
      this.settle(intent, outcome);
      return { ...intent };
    });
  }

  cancel(id: string): Promise<PaymentIntent> {
    return this.locks.run(id, () => this.move(this.require(id), "canceled"));
  }

  /** Provider-reported outcome for an intent left `processing` (e.g. after customer authentication). */
  completeFromProvider(id: string, outcome: ChargeOutcome): Promise<PaymentIntent> {
    return this.locks.run(id, () => {
      const intent = this.require(id);
      if (intent.status !== "processing") throw DomainError.conflict(`payment ${id} is ${intent.status}, not processing`);
      this.settle(intent, outcome);
      return { ...intent };
    });
  }

  refund(id: string, amount?: number, reason?: string): Promise<Refund> {
    return this.locks.run(id, async () => {
      const intent = this.require(id);
      const plan = planRefund(intent, amount);
      await this.d.providers[intent.method].refund({ ...intent }, plan.amount, this.d.platform.clock.now());
      const at = nowIso(this.d.platform);
      const refund = this.refunds.record(intent, plan.amount, at, reason);
      intent.refunded += plan.amount;
      this.move(intent, plan.nextStatus);
      this.d.platform.bus.emit("payment.refunded", { paymentId: id, refundId: refund.id, orderId: intent.orderId, amount: plan.amount, at });
      return refund;
    });
  }

  get(id: string): PaymentIntent | undefined {
    const i = this.intents.get(id);
    return i && { ...i };
  }

  /** Latest intent for an order. */
  forOrder(orderId: string): PaymentIntent | undefined {
    return this.all().find((i) => i.orderId === orderId);
  }

  /** Newest first. */
  all(): PaymentIntent[] {
    return [...this.intents.values()].reverse().map((i) => ({ ...i }));
  }

  invoiceFor(id: string): Invoice | undefined {
    const intent = this.require(id);
    return intent.method === "invoice" ? this.d.invoices.forOrder(intent.orderId) : undefined;
  }

  refundsFor(id: string): Refund[] {
    return this.refunds.forPayment(id);
  }

  refundsBetween(range: DateRange): Refund[] {
    return this.refunds.between(range);
  }

  listRefunds(): Refund[] {
    return this.refunds.all();
  }

  private require(id: string): PaymentIntent {
    const intent = this.intents.get(id);
    if (!intent) throw DomainError.notFound("payment", id);
    return intent;
  }

  private move(intent: PaymentIntent, to: IntentStatus): PaymentIntent {
    assertTransition(intent.status, to);
    intent.status = to;
    return { ...intent };
  }

  private settle(intent: PaymentIntent, outcome: ChargeOutcome): void {
    if (outcome.card) intent.card = outcome.card;
    if (outcome.status === "pending") return;
    const at = nowIso(this.d.platform);
    if (outcome.status === "failed") {
      this.move(intent, "failed");
      intent.failureReason = outcome.reason;
      this.d.platform.bus.emit("payment.failed", { paymentId: intent.id, orderId: intent.orderId, reason: outcome.reason, at });
      return;
    }
    if (outcome.invoice) intent.invoice = outcome.invoice;
    this.move(intent, "succeeded");
    this.d.platform.bus.emit("payment.succeeded", { paymentId: intent.id, orderId: intent.orderId, amount: intent.amount, method: intent.method, at });
  }
}
