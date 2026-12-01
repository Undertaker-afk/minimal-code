import type { Cents } from "../money";
import { inRange, type DateRange } from "../util/dates";
import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import { formatMinor, positiveAmount } from "./currency";
import { isPaid } from "./state-machine";
import type { IntentStatus, PaymentIntent, Refund } from "./types";

export interface RefundPlan {
  amount: Cents;
  nextStatus: IntentStatus;
}

/** Works out how much to refund (default: everything left) and the resulting intent status. */
export function planRefund(intent: PaymentIntent, requested?: number): RefundPlan {
  if (!isPaid(intent.status) || intent.status === "refunded") throw DomainError.conflict(`payment ${intent.id} is ${intent.status} and cannot be refunded`);
  const refundable = intent.amount - intent.refunded;
  const amount = requested === undefined ? refundable : positiveAmount(requested);
  if (amount > refundable) throw DomainError.conflict(`refund exceeds refundable amount of ${formatMinor(refundable)}`);
  return { amount, nextStatus: amount === refundable ? "refunded" : "partially_refunded" };
}

/** Append-only record of refunds, queried by payment and by date for reporting. */
export class RefundLedger {
  private readonly ids = new IdSequence("re");
  private readonly refunds: Refund[] = [];

  record(intent: PaymentIntent, amount: Cents, at: string, reason?: string): Refund {
    const refund: Refund = { id: this.ids.take(), paymentId: intent.id, orderId: intent.orderId, amount, at, ...(reason ? { reason } : {}) };
    this.refunds.push(refund);
    return refund;
  }

  forPayment(paymentId: string): Refund[] {
    return this.refunds.filter((r) => r.paymentId === paymentId);
  }

  between(range: DateRange): Refund[] {
    return this.refunds.filter((r) => inRange(new Date(r.at), range));
  }

  all(): Refund[] {
    return [...this.refunds];
  }
}
