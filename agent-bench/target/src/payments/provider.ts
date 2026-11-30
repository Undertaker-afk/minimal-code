import type { Cents } from "../money";
import type { CardInput, PaymentIntent, PaymentMethod } from "./types";

/** Outcome of asking a provider to take the money. `pending` waits for a webhook. */
export type ChargeOutcome =
  | { status: "succeeded"; card?: PaymentIntent["card"]; invoice?: PaymentIntent["invoice"] }
  | { status: "pending"; card?: PaymentIntent["card"] }
  | { status: "failed"; reason: string; card?: PaymentIntent["card"] };

export interface ChargeRequest {
  intent: PaymentIntent;
  card?: CardInput;
  now: Date;
}

export interface PaymentProvider {
  readonly method: PaymentMethod;
  charge(req: ChargeRequest): Promise<ChargeOutcome>;
  refund(intent: PaymentIntent, amount: Cents, now: Date): Promise<void>;
}
