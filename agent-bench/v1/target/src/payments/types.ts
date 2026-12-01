import type { Cents } from "../money";

export type PaymentMethod = "card" | "invoice";

export type IntentStatus =
  | "requires_confirmation"
  | "processing"
  | "succeeded"
  | "failed"
  | "canceled"
  | "partially_refunded"
  | "refunded";

export interface PaymentIntent {
  id: string;
  orderId: string;
  amount: Cents;
  currency: "EUR";
  method: PaymentMethod;
  status: IntentStatus;
  createdAt: string;
  failureReason?: string;
  card?: { brand: string; last4: string };
  invoice?: { number: string; dueDate: string };
  /** Sum of all refunds so far. */
  refunded: Cents;
}

export interface Refund {
  id: string;
  paymentId: string;
  orderId: string;
  amount: Cents;
  reason?: string;
  /** ISO timestamp of the refund. */
  at: string;
}

export interface CardInput {
  number: string;
  expMonth: number;
  expYear: number;
  cvc: string;
  name: string;
}
