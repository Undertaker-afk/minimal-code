import type { Cents } from "../money";

export type GiftCardStatus = "active" | "redeemed" | "expired" | "voided";

export interface GiftCard {
  id: string;
  /** Normalized display form: XXXX-XXXX-XXXX-XXXX. */
  code: string;
  initialBalance: Cents;
  balance: Cents;
  currency: "EUR";
  status: GiftCardStatus;
  purchaserEmail?: string;
  recipientEmail?: string;
  note?: string;
  issuedAt: string;
  expiresAt?: string;
  lastActivityAt: string;
  voidedAt?: string;
  voidReason?: string;
}

export type LedgerEntryKind = "issued" | "redeemed" | "adjusted" | "voided" | "expired";

export interface LedgerEntry {
  id: string;
  cardId: string;
  kind: LedgerEntryKind;
  /** Positive credits the card, negative debits it. */
  amount: Cents;
  balanceAfter: Cents;
  reference?: string;
  note?: string;
  at: string;
}

export interface IssueGiftCardInput {
  amount: Cents;
  purchaserEmail?: string;
  recipientEmail?: string;
  note?: string;
  expiresAt?: string;
}

export interface RedeemGiftCardInput {
  code: string;
  amount: Cents;
  reference?: string;
  note?: string;
}

export interface AdjustGiftCardInput {
  amount: Cents;
  reference?: string;
  note?: string;
}

export interface RedemptionResult {
  card: GiftCard;
  entry: LedgerEntry;
  redeemed: Cents;
  remaining: Cents;
}

export interface GiftCardSummary {
  card: GiftCard;
  ledger: LedgerEntry[];
  totalRedeemed: Cents;
  totalAdjusted: Cents;
}

export interface GiftCardFilters {
  status?: GiftCardStatus;
  purchaserEmail?: string;
  recipientEmail?: string;
}

export interface GiftCardPublicView {
  id: string;
  maskedCode: string;
  initialBalance: Cents;
  balance: Cents;
  currency: "EUR";
  status: GiftCardStatus;
  issuedAt: string;
  expiresAt: string | null;
  lastActivityAt: string;
}

/** Transfer moves part of the balance from one card to another. */
export interface TransferGiftCardInput {
  fromCardId: string;
  toCode: string;
  amount: Cents;
  reference?: string;
}

export interface BatchIssueInput {
  count: number;
  amount: Cents;
  purchaserEmail?: string;
  recipientEmail?: string;
  note?: string;
  expiresAt?: string;
}

export interface BatchIssueResult {
  cards: GiftCard[];
  entries: LedgerEntry[];
  totalIssued: Cents;
}

export interface TransferResult {
  fromCard: GiftCard;
  toCard: GiftCard;
  entry: LedgerEntry;
  redeemed: Cents;
  remainingFrom: Cents;
  remainingTo: Cents;
}

export interface GiftCardReconcileInput {
  cardId: string;
  adjustments: {
    kind: LedgerEntryKind;
    amount: Cents;
    reference?: string;
    note?: string;
  }[];
}

export interface GiftCardReconcileResult {
  card: GiftCard;
  entries: LedgerEntry[];
  totalAdjusted: Cents;
}
