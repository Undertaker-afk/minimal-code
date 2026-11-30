import type { Cents } from "../../money";
import type { InvoiceBook } from "../invoice";
import type { ChargeOutcome, ChargeRequest, PaymentProvider } from "../provider";
import type { PaymentIntent } from "../types";

/** Pay on account: the order is accepted immediately and an invoice is issued. */
export class InvoiceProvider implements PaymentProvider {
  readonly method = "invoice" as const;

  constructor(private readonly book: InvoiceBook) {}

  async charge({ intent, now }: ChargeRequest): Promise<ChargeOutcome> {
    const invoice = this.book.issue(intent.orderId, now).addItem(`Order ${intent.orderId}`, intent.amount);
    return { status: "succeeded", invoice: { number: invoice.number, dueDate: invoice.dueDate } };
  }

  async refund(intent: PaymentIntent, amount: Cents): Promise<void> {
    this.book.forOrder(intent.orderId)?.addCredit(`Credit note for ${intent.id}`, amount);
  }
}
