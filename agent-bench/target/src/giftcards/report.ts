import type { Cents } from "../money";
import type { GiftCard, LedgerEntry } from "./types";

export interface GiftCardBreakdown {
  totalCards: number;
  active: number;
  redeemed: number;
  expired: number;
  voided: number;
  totalIssued: Cents;
  totalBalance: Cents;
  totalRedeemed: Cents;
  totalVoided: Cents;
}

export function giftCardBreakdown(cards: GiftCard[]): GiftCardBreakdown {
  let active = 0, redeemed = 0, expired = 0, voided = 0;
  let totalIssued = 0, totalBalance = 0, totalRedeemed = 0, totalVoided = 0;
  for (const c of cards) {
    if (c.status === "active") active++;
    else if (c.status === "redeemed") redeemed++;
    else if (c.status === "expired") expired++;
    else if (c.status === "voided") voided++;
    totalIssued += c.initialBalance;
    totalBalance += c.balance;
    totalRedeemed += Math.max(0, c.initialBalance - c.balance - (c.status === "voided" ? c.initialBalance : 0));
    if (c.status === "voided") totalVoided += c.initialBalance;
  }
  return {
    totalCards: cards.length,
    active, redeemed, expired, voided,
    totalIssued: totalIssued as Cents,
    totalBalance: totalBalance as Cents,
    totalRedeemed: totalRedeemed as Cents,
    totalVoided: totalVoided as Cents,
  };
}

export interface GiftCardLedgerTotals {
  issued: Cents;
  redeemed: Cents;
  adjusted: Cents;
  voided: Cents;
  expired: Cents;
  net: Cents;
}

export function ledgerTotals(entries: LedgerEntry[]): GiftCardLedgerTotals {
  let issued = 0, redeemed = 0, adjusted = 0, voided = 0, expired = 0;
  for (const e of entries) {
    if (e.kind === "issued") issued += e.amount;
    else if (e.kind === "redeemed") redeemed += -e.amount;
    else if (e.kind === "adjusted") adjusted += e.amount;
    else if (e.kind === "voided") voided += -e.amount;
    else if (e.kind === "expired") expired += -e.amount;
  }
  const net = issued - redeemed + adjusted - voided - expired;
  return {
    issued: issued as Cents,
    redeemed: redeemed as Cents,
    adjusted: adjusted as Cents,
    voided: voided as Cents,
    expired: expired as Cents,
    net: net as Cents,
  };
}

export interface GiftCardAgingBucket {
  label: string;
  minDays: number;
  maxDays: number | null;
  count: number;
  balance: Cents;
}

export function agingBuckets(cards: GiftCard[], at: string): GiftCardAgingBucket[] {
  const buckets: GiftCardAgingBucket[] = [
    { label: "0-30", minDays: 0, maxDays: 30, count: 0, balance: 0 as Cents },
    { label: "31-90", minDays: 31, maxDays: 90, count: 0, balance: 0 as Cents },
    { label: "91-180", minDays: 91, maxDays: 180, count: 0, balance: 0 as Cents },
    { label: "181-365", minDays: 181, maxDays: 365, count: 0, balance: 0 as Cents },
    { label: "366+", minDays: 366, maxDays: null, count: 0, balance: 0 as Cents },
  ];
  const now = new Date(at).getTime();
  for (const c of cards) {
    if (c.status !== "active") continue;
    const age = Math.floor((now - new Date(c.issuedAt).getTime()) / 86_400_000);
    for (const b of buckets) {
      if (age >= b.minDays && (b.maxDays === null || age <= b.maxDays)) {
        b.count++;
        b.balance = (b.balance + c.balance) as Cents;
        break;
      }
    }
  }
  return buckets;
}

export interface MonthlyIssuance {
  month: string; // YYYY-MM
  count: number;
  totalIssued: Cents;
  totalRedeemed: Cents;
}

export function monthlyIssuance(cards: GiftCard[], ledger: LedgerEntry[]): MonthlyIssuance[] {
  const byMonth = new Map<string, MonthlyIssuance>();
  for (const c of cards) {
    const month = c.issuedAt.slice(0, 7);
    const m = byMonth.get(month) ?? { month, count: 0, totalIssued: 0 as Cents, totalRedeemed: 0 as Cents };
    m.count++;
    m.totalIssued = (m.totalIssued + c.initialBalance) as Cents;
    byMonth.set(month, m);
  }
  for (const e of ledger) {
    if (e.kind !== "redeemed") continue;
    const month = e.at.slice(0, 7);
    const m = byMonth.get(month) ?? { month, count: 0, totalIssued: 0 as Cents, totalRedeemed: 0 as Cents };
    m.totalRedeemed = (m.totalRedeemed + -e.amount) as Cents;
    byMonth.set(month, m);
  }
  return [...byMonth.values()].sort((a, b) => a.month.localeCompare(b.month));
}

export function topPurchasers(cards: GiftCard[], limit = 10): { email: string; count: number; totalIssued: Cents }[] {
  const byEmail = new Map<string, { email: string; count: number; totalIssued: Cents }>();
  for (const c of cards) {
    const email = c.purchaserEmail;
    if (!email) continue;
    const r = byEmail.get(email) ?? { email, count: 0, totalIssued: 0 as Cents };
    r.count++;
    r.totalIssued = (r.totalIssued + c.initialBalance) as Cents;
    byEmail.set(email, r);
  }
  return [...byEmail.values()].sort((a, b) => b.totalIssued - a.totalIssued || b.count - a.count).slice(0, limit);
}
