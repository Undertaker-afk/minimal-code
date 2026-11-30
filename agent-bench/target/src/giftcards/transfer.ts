import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { nowIso, type Platform } from "../platform/platform";
import type { GiftCard, LedgerEntry, TransferGiftCardInput, TransferResult } from "./types";
import { maskGiftCardCode } from "./codes";

export interface TransferValidation {
  ok: boolean;
  reason?: string;
}

export function validateTransferInput(
  input: TransferGiftCardInput,
  from: GiftCard,
  to: GiftCard,
): TransferValidation {
  if (from.id === to.id) {
    return { ok: false, reason: "cannot transfer to the same card" };
  }
  if (from.currency !== to.currency) {
    return { ok: false, reason: "currency mismatch" };
  }
  if (from.status !== "active") {
    return { ok: false, reason: `source card ${maskGiftCardCode(from.code)} is not active` };
  }
  if (to.status !== "active") {
    return { ok: false, reason: `destination card ${maskGiftCardCode(to.code)} is not active` };
  }
  if (input.amount <= 0) {
    return { ok: false, reason: "amount must be positive" };
  }
  if (input.amount > from.balance) {
    return { ok: false, reason: "amount exceeds source balance" };
  }
  return { ok: true };
}

export function buildTransferEntries(
  from: GiftCard,
  to: GiftCard,
  amount: Cents,
  ids: { debitId: string; creditId: string },
  platform: Platform,
  reference?: string,
): { debit: LedgerEntry; credit: LedgerEntry } {
  const at = nowIso(platform);
  const ref = reference?.trim() || `transfer:${from.id}->${to.id}`;
  const debit: LedgerEntry = {
    id: ids.debitId,
    cardId: from.id,
    kind: "redeemed",
    amount: -amount as Cents,
    balanceAfter: (from.balance - amount) as Cents,
    reference: ref,
    note: `transfer to ${maskGiftCardCode(to.code)}`,
    at,
  };
  const credit: LedgerEntry = {
    id: ids.creditId,
    cardId: to.id,
    kind: "adjusted",
    amount,
    balanceAfter: (to.balance + amount) as Cents,
    reference: ref,
    note: `transfer from ${maskGiftCardCode(from.code)}`,
    at,
  };
  return { debit, credit };
}

export function applyTransfer(
  from: GiftCard,
  to: GiftCard,
  debit: LedgerEntry,
  credit: LedgerEntry,
): { fromCard: GiftCard; toCard: GiftCard } {
  const fromCard: GiftCard = {
    ...from,
    balance: debit.balanceAfter,
    status: debit.balanceAfter === 0 ? "redeemed" : "active",
    lastActivityAt: debit.at,
  };
  const toCard: GiftCard = {
    ...to,
    balance: credit.balanceAfter,
    status: "active",
    lastActivityAt: credit.at,
  };
  return { fromCard, toCard };
}

export function assertTransfer(
  input: TransferGiftCardInput,
  from: GiftCard,
  to: GiftCard,
): void {
  const validation = validateTransferInput(input, from, to);
  if (!validation.ok) {
    throw DomainError.invalid(validation.reason ?? "invalid transfer");
  }
  assertCents(input.amount, "amount");
}