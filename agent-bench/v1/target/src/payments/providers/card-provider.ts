import { DomainError } from "../../util/result";
import { checkCard, isExpired } from "../card";
import type { ChargeOutcome, ChargeRequest, PaymentProvider } from "../provider";

/** Test numbers with a fixed outcome, modelled on the usual sandbox conventions. */
const SCENARIOS: Record<string, string> = {
  "4000000000000002": "card_declined",
  "4000000000009995": "insufficient_funds",
  "4000000000003220": "pending", // needs customer authentication; settled by webhook
};

/** In-memory fake card acquirer. */
export class CardProvider implements PaymentProvider {
  readonly method = "card" as const;

  async charge({ card, now }: ChargeRequest): Promise<ChargeOutcome> {
    if (!card) throw DomainError.invalid("card details are required for card payments");
    const checked = checkCard(card);
    const summary = { brand: checked.brand, last4: checked.last4 };
    if (isExpired(card.expMonth, card.expYear, now)) return { status: "failed", reason: "expired_card", card: summary };
    const scenario = SCENARIOS[checked.digits];
    if (scenario === "pending") return { status: "pending", card: summary };
    if (scenario) return { status: "failed", reason: scenario, card: summary };
    return { status: "succeeded", card: summary };
  }

  async refund(): Promise<void> {
    // The fake acquirer accepts every refund of a captured charge.
  }
}
