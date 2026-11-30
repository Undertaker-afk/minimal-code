import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import { nowIso, type Platform } from "../platform/platform";
import { GiftCardRepository } from "./repository";
import { formatGiftCardCode, maskGiftCardCode, normalizeRawCode, parseGiftCardCode, randomCodeBody } from "./codes";
import { issueBatchCards, type BatchIssueOptions } from "./batch";
import { buildReconcileEntries, computeReconcileTotal, summarizeReconciliation } from "./reconcile";
import { applyTransfer, assertTransfer, buildTransferEntries } from "./transfer";
import { queryGiftCards, type GiftCardPage, type GiftCardQuery } from "./filters";
import { isExpiringSoon, daysUntilExpiry } from "./expiry";
import type {
  AdjustGiftCardInput,
  BatchIssueInput,
  BatchIssueResult,
  GiftCard,
  GiftCardFilters,
  GiftCardPublicView,
  GiftCardReconcileInput,
  GiftCardReconcileResult,
  GiftCardSummary,
  IssueGiftCardInput,
  LedgerEntry,
  RedeemGiftCardInput,
  RedemptionResult,
  TransferGiftCardInput,
  TransferResult,
} from "./types";

export class GiftCardService {
  private readonly repo = new GiftCardRepository();
  private readonly ids = new IdSequence("gc");
  private readonly entryIds = new IdSequence("gcl");

  constructor(private readonly platform: Platform) {}

  issue(input: IssueGiftCardInput): GiftCard {
    const amount = assertCents(input.amount, "amount");
    if (amount < 500 || amount > 200_000) {
      throw DomainError.invalid("gift card amount must be between 500 and 200000", [
        { path: "amount", message: `amount must be in [500, 200000] cents` },
      ]);
    }

    const now = nowIso(this.platform);
    const id = this.ids.take();
    const card: GiftCard = {
      id,
      code: formatGiftCardCode(randomCodeBody(Math.random)),
      initialBalance: amount,
      balance: amount,
      currency: "EUR",
      status: "active",
      purchaserEmail: normalizeEmail(input.purchaserEmail),
      recipientEmail: normalizeEmail(input.recipientEmail),
      note: cleanNote(input.note),
      issuedAt: now,
      expiresAt: normalizeExpiresAt(input.expiresAt),
      lastActivityAt: now,
    };

    const entry: LedgerEntry = {
      id: this.entryIds.take(),
      cardId: id,
      kind: "issued",
      amount,
      balanceAfter: amount,
      at: now,
    };

    this.repo.save(card);
    this.repo.appendEntry(entry);
    return { ...card };
  }

  get(id: string): GiftCard {
    const card = this.repo.findById(id);
    if (!card) throw DomainError.notFound("gift card", id);
    return { ...card };
  }

  getByCode(code: string): GiftCard {
    const card = this.repo.findByCode(parseGiftCardCode(code));
    if (!card) throw DomainError.notFound("gift card", maskGiftCardCode(formatGiftCardCode(normalizeRawCode(code))));
    return { ...card };
  }

  getSummary(id: string): GiftCardSummary {
    const card = this.get(id);
    const ledger = this.repo.ledgerFor(id);
    let totalRedeemed = 0;
    let totalAdjusted = 0;
    for (const entry of ledger) {
      if (entry.kind === "redeemed") totalRedeemed += -entry.amount;
      if (entry.kind === "adjusted") totalAdjusted += entry.amount;
    }
    return {
      card,
      ledger,
      totalRedeemed: totalRedeemed as Cents,
      totalAdjusted: totalAdjusted as Cents,
    };
  }

  summary(id: string): GiftCardSummary {
    return this.getSummary(id);
  }

  list(filters: GiftCardFilters = {}): GiftCard[] {
    return this.repo.filter(filters).map((card) => ({ ...card }));
  }

  redeem(input: RedeemGiftCardInput): RedemptionResult {
    const amount = assertCents(input.amount, "amount");
    if (amount <= 0) {
      throw DomainError.invalid("redemption amount must be positive", [
        { path: "amount", message: "must be > 0" },
      ]);
    }

    const current = this.repo.findByCode(parseGiftCardCode(input.code));
    if (!current) throw DomainError.notFound("gift card", "code");

    const now = nowIso(this.platform);
    this.expireIfNeeded(current, now);

    if (current.status === "voided") {
      throw DomainError.conflict(`gift card ${maskGiftCardCode(current.code)} is voided`);
    }
    if (current.status === "expired") {
      throw DomainError.conflict(`gift card ${maskGiftCardCode(current.code)} has expired`);
    }
    if (current.status === "redeemed" || current.balance <= 0) {
      throw DomainError.conflict(`gift card ${maskGiftCardCode(current.code)} has no remaining balance`);
    }
    if (amount > current.balance) {
      throw DomainError.invalid("redemption amount exceeds remaining balance", [
        { path: "amount", message: `max ${current.balance}` },
      ]);
    }

    const nextBalance = (current.balance - amount) as Cents;
    const nextStatus = nextBalance === 0 ? "redeemed" : "active";
    const entry: LedgerEntry = {
      id: this.entryIds.take(),
      cardId: current.id,
      kind: "redeemed",
      amount: -amount as Cents,
      balanceAfter: nextBalance,
      reference: cleanNote(input.reference),
      note: cleanNote(input.note),
      at: now,
    };

    const updated: GiftCard = {
      ...current,
      balance: nextBalance,
      status: nextStatus,
      lastActivityAt: now,
    };

    this.repo.save(updated);
    this.repo.appendEntry(entry);

    return { card: { ...updated }, entry, redeemed: amount, remaining: nextBalance };
  }

  adjust(id: string, input: AdjustGiftCardInput): { card: GiftCard; entry: LedgerEntry } {
    const amount = assertCents(input.amount, "amount");
    if (amount === 0) {
      throw DomainError.invalid("adjustment amount cannot be zero", [
        { path: "amount", message: "must be non-zero" },
      ]);
    }

    const current = this.get(id);
    const now = nowIso(this.platform);
    this.expireIfNeeded(current, now);
    if (current.status === "voided") {
      throw DomainError.conflict("cannot adjust a voided gift card");
    }
    if (current.status === "expired") {
      throw DomainError.conflict("cannot adjust an expired gift card");
    }

    const nextBalance = current.balance + amount;
    if (nextBalance < 0) {
      throw DomainError.invalid("adjustment would make balance negative", [
        { path: "amount", message: `balance would become ${nextBalance}` },
      ]);
    }

    const entry: LedgerEntry = {
      id: this.entryIds.take(),
      cardId: current.id,
      kind: "adjusted",
      amount: amount as Cents,
      balanceAfter: nextBalance as Cents,
      reference: cleanNote(input.reference),
      note: cleanNote(input.note),
      at: now,
    };

    const updated: GiftCard = {
      ...current,
      balance: nextBalance as Cents,
      status: nextBalance === 0 ? "redeemed" : "active",
      lastActivityAt: now,
    };

    this.repo.save(updated);
    this.repo.appendEntry(entry);
    return { card: { ...updated }, entry };
  }

  void(id: string, reason?: string): GiftCard {
    const current = this.get(id);
    if (current.status === "voided") return current;
    if (current.balance === 0 && current.status === "redeemed") {
      throw DomainError.conflict("cannot void a fully redeemed gift card");
    }

    const now = nowIso(this.platform);
    const entry: LedgerEntry = {
      id: this.entryIds.take(),
      cardId: current.id,
      kind: "voided",
      amount: -current.balance as Cents,
      balanceAfter: 0 as Cents,
      note: cleanNote(reason),
      at: now,
    };

    const updated: GiftCard = {
      ...current,
      balance: 0 as Cents,
      status: "voided",
      voidedAt: now,
      voidReason: cleanNote(reason),
      lastActivityAt: now,
    };

    this.repo.save(updated);
    this.repo.appendEntry(entry);
    return { ...updated };
  }

  voidCard(id: string, reason?: string): GiftCard {
    return this.void(id, reason);
  }

  balance(code: string): { cardId: string; balance: Cents; status: GiftCard["status"] } {
    const card = this.getByCode(code);
    this.expireIfNeeded(card, nowIso(this.platform));
    const fresh = this.repo.findById(card.id)!;
    return { cardId: fresh.id, balance: fresh.balance, status: fresh.status };
  }

  validateCode(code: string): { valid: boolean; normalized?: string; masked?: string; reason?: string } {
    try {
      const normalized = parseGiftCardCode(code);
      const formatted = formatGiftCardCode(normalized);
      return { valid: true, normalized: formatted, masked: maskGiftCardCode(formatted) };
    } catch (e) {
      return { valid: false, reason: e instanceof Error ? e.message : "invalid code" };
    }
  }


  query(filters: GiftCardQuery = {}): GiftCardPage {
    return queryGiftCards(this.repo.all(), filters);
  }

  transfer(input: TransferGiftCardInput): TransferResult {
    const amount = assertCents(input.amount, "amount");
    if (amount <= 0) {
      throw DomainError.invalid("transfer amount must be positive", [{ path: "amount", message: "must be > 0" }]);
    }
    const from = this.get(input.fromCardId);
    const to = this.getByCode(input.toCode);
    const now = nowIso(this.platform);
    this.expireIfNeeded(from, now);
    this.expireIfNeeded(to, now);
    const freshFrom = this.repo.findById(from.id)!;
    const freshTo = this.repo.findById(to.id)!;
    assertTransfer({ ...input, amount }, freshFrom, freshTo);
    const entries = buildTransferEntries(
      freshFrom,
      freshTo,
      amount,
      { debitId: this.entryIds.take(), creditId: this.entryIds.take() },
      this.platform,
      input.reference,
    );
    const { fromCard, toCard } = applyTransfer(freshFrom, freshTo, entries.debit, entries.credit);
    this.repo.save(fromCard);
    this.repo.save(toCard);
    this.repo.appendEntry(entries.debit);
    this.repo.appendEntry(entries.credit);
    return {
      fromCard: { ...fromCard },
      toCard: { ...toCard },
      entry: entries.debit,
      redeemed: amount,
      remainingFrom: fromCard.balance,
      remainingTo: toCard.balance,
    };
  }

  batchIssue(input: BatchIssueInput, opts: BatchIssueOptions = {}): BatchIssueResult {
    const result = issueBatchCards(input, this.platform, this.ids, this.entryIds, {
      ...opts,
      onCardIssued: (card) => {
        opts.onCardIssued?.(card);
      },
    });
    for (let i = 0; i < result.cards.length; i++) {
      this.repo.save(result.cards[i]!);
      this.repo.appendEntry(result.entries[i]!);
    }
    return { cards: result.cards.map((c) => ({ ...c })), entries: result.entries.map((e) => ({ ...e })), totalIssued: result.totalIssued };
  }

  expireSweep(): { expired: GiftCard[]; count: number } {
    const now = nowIso(this.platform);
    const expired: GiftCard[] = [];
    for (const card of this.repo.all()) {
      if (this.expireIfNeeded(card, now)) {
        const fresh = this.repo.findById(card.id);
        if (fresh) expired.push({ ...fresh });
      }
    }
    return { expired, count: expired.length };
  }

  reconcile(input: GiftCardReconcileInput): GiftCardReconcileResult {
    const card = this.get(input.cardId);
    const entries = buildReconcileEntries(card, input, () => this.entryIds.take(), this.platform);
    for (const entry of entries) this.repo.appendEntry(entry);
    const last = entries[entries.length - 1]!;
    const updated: GiftCard = {
      ...card,
      balance: last.balanceAfter,
      status: card.status === "voided" ? "voided" : last.balanceAfter === 0 ? "redeemed" : "active",
      lastActivityAt: last.at,
    };
    this.repo.save(updated);
    return { card: { ...updated }, entries, totalAdjusted: computeReconcileTotal(entries) };
  }

  reconcileSummary(id: string) {
    const card = this.get(id);
    return summarizeReconciliation(card, this.repo.ledgerFor(id));
  }

  expiringWithin(days: number): GiftCard[] {
    const at = nowIso(this.platform);
    return this.repo.all().filter((c) => c.status === "active" && isExpiringSoon(c, at, days)).map((c) => ({ ...c }));
  }

  daysUntilExpiry(id: string): number | null {
    const card = this.get(id);
    return daysUntilExpiry(card, nowIso(this.platform));
  }

  publicView(card: GiftCard): GiftCardPublicView {
    return toPublicCard(card);
  }

  private expireIfNeeded(card: GiftCard, at: string): boolean {
    if (card.status !== "active" && card.status !== "redeemed") return false;
    if (!card.expiresAt) return false;
    if (at < card.expiresAt) return false;

    const entry: LedgerEntry = {
      id: this.entryIds.take(),
      cardId: card.id,
      kind: "expired",
      amount: -card.balance as Cents,
      balanceAfter: 0 as Cents,
      note: "expired by policy",
      at,
    };
    const updated: GiftCard = {
      ...card,
      balance: 0 as Cents,
      status: "expired",
      lastActivityAt: at,
    };
    this.repo.save(updated);
    this.repo.appendEntry(entry);
    Object.assign(card, updated);
    return true;
  }
}

export function toPublicCard(card: GiftCard): GiftCardPublicView {
  return {
    id: card.id,
    maskedCode: maskGiftCardCode(card.code),
    initialBalance: card.initialBalance,
    balance: card.balance,
    currency: card.currency,
    status: card.status,
    issuedAt: card.issuedAt,
    expiresAt: card.expiresAt ?? null,
    lastActivityAt: card.lastActivityAt,
  };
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
