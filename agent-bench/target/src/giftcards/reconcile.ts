import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { nowIso, type Platform } from "../platform/platform";
import type { GiftCard, GiftCardReconcileInput, GiftCardReconcileResult, LedgerEntry } from "./types";

export interface GiftCardReconcileSummary {
  cardId: string;
  expectedBalance: Cents;
  actualBalance: Cents;
  delta: Cents;
  isBalanced: boolean;
}

export function summarizeReconciliation(
  card: GiftCard,
  ledger: LedgerEntry[],
): GiftCardReconcileSummary {
  const expected = ledger.reduce((sum, e) => sum + e.amount, 0);
  const delta = card.balance - expected;
  return {
    cardId: card.id,
    expectedBalance: expected as Cents,
    actualBalance: card.balance,
    delta: delta as Cents,
    isBalanced: delta === 0,
  };
}

export function buildReconcileEntries(
  card: GiftCard,
  input: GiftCardReconcileInput,
  idFor: () => string,
  platform: Platform,
): LedgerEntry[] {
  if (input.cardId !== card.id) {
    throw DomainError.invalid("reconcile input cardId does not match card");
  }
  if (input.adjustments.length === 0) {
    throw DomainError.invalid("reconcile requires at least one adjustment");
  }
  const at = nowIso(platform);
  let balance = card.balance;
  const entries: LedgerEntry[] = [];
  for (const adj of input.adjustments) {
    const amount = assertCents(adj.amount, "amount");
    if (amount === 0) {
      throw DomainError.invalid("adjustment amount cannot be zero");
    }
    const nextBalance = balance + amount;
    if (nextBalance < 0) {
      throw DomainError.invalid("reconciliation adjustment would make balance negative", [
        { path: "amount", message: `balance would become ${nextBalance}` },
      ]);
    }
    balance = nextBalance;
    entries.push({
      id: idFor(),
      cardId: card.id,
      kind: adj.kind,
      amount,
      balanceAfter: balance as Cents,
      reference: adj.reference?.trim() || undefined,
      note: adj.note?.trim() || undefined,
      at,
    });
  }
  return entries;
}

export function applyReconcileEntries(card: GiftCard, entries: LedgerEntry[]): GiftCard {
  if (entries.length === 0) return card;
  const last = entries[entries.length - 1]!;
  const at = last.at;
  let status = card.status;
  if (status === "voided") status = "voided";
  else if (last.balanceAfter === 0) status = "redeemed";
  else status = "active";
  return {
    ...card,
    balance: last.balanceAfter,
    status,
    lastActivityAt: at,
  };
}

export function computeReconcileTotal(entries: LedgerEntry[]): Cents {
  return entries.reduce((sum, e) => sum + e.amount, 0) as Cents;
}