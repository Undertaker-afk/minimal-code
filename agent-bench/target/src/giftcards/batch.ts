import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { nowIso, type Platform } from "../platform/platform";
import { formatGiftCardCode, randomCodeBody } from "./codes";
import type { BatchIssueInput, BatchIssueResult, GiftCard, LedgerEntry } from "./types";
import { IdSequence } from "../util/ids";

export interface BatchIssueOptions {
  maxCount?: number;
  onCardIssued?: (card: GiftCard) => void;
}

export const MAX_BATCH_ISSUE = 100;

export function validateBatchIssueInput(input: BatchIssueInput, opts: BatchIssueOptions = {}): void {
  const max = opts.maxCount ?? MAX_BATCH_ISSUE;
  if (!Number.isInteger(input.count) || input.count < 1) {
    throw DomainError.invalid("batch count must be a positive integer", [
      { path: "count", message: "must be >= 1" },
    ]);
  }
  if (input.count > max) {
    throw DomainError.invalid(`batch count exceeds maximum of ${max}`, [
      { path: "count", message: `must be <= ${max}` },
    ]);
  }
  const amount = assertCents(input.amount, "amount");
  if (amount <= 0) {
    throw DomainError.invalid("amount must be positive", [
      { path: "amount", message: "must be > 0" },
    ]);
  }
}

export function issueBatchCards(
  input: BatchIssueInput,
  platform: Platform,
  ids: IdSequence,
  entryIds: IdSequence,
  opts: BatchIssueOptions = {},
): BatchIssueResult {
  validateBatchIssueInput(input, opts);
  const amount = assertCents(input.amount, "amount");
  const at = nowIso(platform);
  const cards: GiftCard[] = [];
  const entries: LedgerEntry[] = [];
  for (let i = 0; i < input.count; i++) {
    const id = ids.take();
    const code = formatGiftCardCode(randomCodeBody(Math.random));
    const card: GiftCard = {
      id,
      code,
      initialBalance: amount,
      balance: amount,
      currency: "EUR",
      status: "active",
      purchaserEmail: normalizeEmail(input.purchaserEmail),
      recipientEmail: normalizeEmail(input.recipientEmail),
      note: cleanNote(input.note),
      issuedAt: at,
      expiresAt: normalizeExpiresAt(input.expiresAt),
      lastActivityAt: at,
    };
    const entry: LedgerEntry = {
      id: entryIds.take(),
      cardId: id,
      kind: "issued",
      amount,
      balanceAfter: amount,
      at,
    };
    cards.push(card);
    entries.push(entry);
    opts.onCardIssued?.(card);
  }
  return { cards, entries, totalIssued: (amount * input.count) as Cents };
}

function normalizeEmail(value?: string): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim().toLowerCase();
  return trimmed.length ? trimmed : undefined;
}

function cleanNote(value?: string): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed.length ? trimmed.slice(0, 280) : undefined;
}

function normalizeExpiresAt(value?: string): string | undefined {
  if (value === undefined) return undefined;
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) {
    throw DomainError.invalid("expiresAt must be a valid ISO timestamp");
  }
  return d.toISOString();
}