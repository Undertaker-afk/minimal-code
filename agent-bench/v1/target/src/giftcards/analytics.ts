import type { Cents } from "../money";
import type { GiftCard, LedgerEntry } from "./types";

export interface GiftCardVelocity {
  cardId: string;
  issuedAt: string;
  firstRedeemAt?: string;
  lastRedeemAt?: string;
  daysToFirstRedeem?: number;
  daysToFullyRedeemed?: number;
  redemptionCount: number;
  redeemedAmount: Cents;
}

export function cardVelocity(card: GiftCard, entries: LedgerEntry[]): GiftCardVelocity {
  const redemptions = entries.filter((e) => e.cardId === card.id && e.kind === "redeemed").sort((a, b) => a.at.localeCompare(b.at));
  const firstRedeemAt = redemptions[0]?.at;
  const lastRedeemAt = redemptions[redemptions.length - 1]?.at;
  const redeemedAmount = redemptions.reduce((s, e) => s + -e.amount, 0) as Cents;
  const fullyRedeemedEntry = entries.find((e) => e.cardId === card.id && e.balanceAfter === 0 && (e.kind === "redeemed" || e.kind === "voided" || e.kind === "expired"));
  return {
    cardId: card.id,
    issuedAt: card.issuedAt,
    firstRedeemAt,
    lastRedeemAt,
    daysToFirstRedeem: firstRedeemAt ? daysBetween(card.issuedAt, firstRedeemAt) : undefined,
    daysToFullyRedeemed: fullyRedeemedEntry ? daysBetween(card.issuedAt, fullyRedeemedEntry.at) : undefined,
    redemptionCount: redemptions.length,
    redeemedAmount,
  };
}

export function portfolioVelocity(cards: GiftCard[], entries: LedgerEntry[]): GiftCardVelocity[] {
  return cards.map((c) => cardVelocity(c, entries));
}

export interface RedemptionCohort {
  cohort: string; // YYYY-MM
  cardsIssued: number;
  redeemedWithin30d: number;
  redeemedWithin90d: number;
  fullyRedeemedWithin90d: number;
}

export function redemptionCohorts(cards: GiftCard[], entries: LedgerEntry[]): RedemptionCohort[] {
  const byCohort = new Map<string, RedemptionCohort>();
  for (const card of cards) {
    const cohort = card.issuedAt.slice(0, 7);
    const c = byCohort.get(cohort) ?? { cohort, cardsIssued: 0, redeemedWithin30d: 0, redeemedWithin90d: 0, fullyRedeemedWithin90d: 0 };
    c.cardsIssued++;
    const v = cardVelocity(card, entries);
    if (v.daysToFirstRedeem !== undefined) {
      if (v.daysToFirstRedeem <= 30) c.redeemedWithin30d++;
      if (v.daysToFirstRedeem <= 90) c.redeemedWithin90d++;
    }
    if (v.daysToFullyRedeemed !== undefined && v.daysToFullyRedeemed <= 90) c.fullyRedeemedWithin90d++;
    byCohort.set(cohort, c);
  }
  return [...byCohort.values()].sort((a, b) => a.cohort.localeCompare(b.cohort));
}

export interface LiabilitySnapshot {
  at: string;
  outstandingBalance: Cents;
  activeCards: number;
  expiredBalance: Cents;
  voidedBalance: Cents;
}

export function liabilitySnapshot(cards: GiftCard[], at: string): LiabilitySnapshot {
  let outstandingBalance = 0;
  let activeCards = 0;
  let expiredBalance = 0;
  let voidedBalance = 0;
  for (const c of cards) {
    if (c.status === "active") {
      activeCards++;
      outstandingBalance += c.balance;
    } else if (c.status === "expired") {
      expiredBalance += c.initialBalance;
    } else if (c.status === "voided") {
      voidedBalance += c.initialBalance;
    }
  }
  return {
    at,
    outstandingBalance: outstandingBalance as Cents,
    activeCards,
    expiredBalance: expiredBalance as Cents,
    voidedBalance: voidedBalance as Cents,
  };
}

export interface BreakageEstimate {
  outstandingBalance: Cents;
  expectedBreakage: Cents;
  breakageRate: number;
  recognizedBreakage: Cents;
}

export function estimateBreakage(cards: GiftCard[], breakageRate: number): BreakageEstimate {
  if (breakageRate < 0 || breakageRate > 1) throw new Error("breakageRate must be 0..1");
  let outstanding = 0;
  let recognized = 0;
  for (const c of cards) {
    if (c.status === "active") outstanding += c.balance;
    if (c.status === "expired" || c.status === "voided") recognized += c.initialBalance - c.balance;
  }
  const expectedBreakage = Math.round(outstanding * breakageRate) as Cents;
  return {
    outstandingBalance: outstanding as Cents,
    expectedBreakage,
    breakageRate,
    recognizedBreakage: recognized as Cents,
  };
}

function daysBetween(a: string, b: string): number {
  return Math.max(0, Math.floor((new Date(b).getTime() - new Date(a).getTime()) / 86_400_000));
}
