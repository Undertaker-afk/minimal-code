import type { GiftCard, GiftCardFilters, GiftCardStatus } from "./types";

export interface GiftCardQuery {
  status?: GiftCardStatus;
  purchaserEmail?: string;
  recipientEmail?: string;
  minBalance?: number;
  maxBalance?: number;
  issuedAfter?: string;
  issuedBefore?: string;
  expiresAfter?: string;
  expiresBefore?: string;
  search?: string;
  limit?: number;
  offset?: number;
}

export interface GiftCardPage {
  items: GiftCard[];
  total: number;
  limit: number;
  offset: number;
}

export function applyGiftCardFilters(cards: GiftCard[], filters: GiftCardFilters): GiftCard[] {
  let items = [...cards];
  if (filters.status) items = items.filter((c) => c.status === filters.status);
  if (filters.purchaserEmail) {
    const needle = filters.purchaserEmail.trim().toLowerCase();
    items = items.filter((c) => c.purchaserEmail === needle);
  }
  if (filters.recipientEmail) {
    const needle = filters.recipientEmail.trim().toLowerCase();
    items = items.filter((c) => c.recipientEmail === needle);
  }
  return items;
}

export function queryGiftCards(cards: GiftCard[], query: GiftCardQuery): GiftCardPage {
  let items = applyGiftCardFilters(cards, query);
  if (query.minBalance !== undefined) {
    items = items.filter((c) => c.balance >= query.minBalance!);
  }
  if (query.maxBalance !== undefined) {
    items = items.filter((c) => c.balance <= query.maxBalance!);
  }
  if (query.issuedAfter) {
    items = items.filter((c) => c.issuedAt >= query.issuedAfter!);
  }
  if (query.issuedBefore) {
    items = items.filter((c) => c.issuedAt <= query.issuedBefore!);
  }
  if (query.expiresAfter) {
    items = items.filter((c) => (c.expiresAt ?? "") >= query.expiresAfter!);
  }
  if (query.expiresBefore) {
    items = items.filter((c) => c.expiresAt !== undefined && c.expiresAt <= query.expiresBefore!);
  }
  if (query.search) {
    const needle = query.search.trim().toLowerCase();
    items = items.filter(
      (c) =>
        c.code.toLowerCase().includes(needle) ||
        c.id.toLowerCase().includes(needle) ||
        (c.purchaserEmail ?? "").includes(needle) ||
        (c.recipientEmail ?? "").includes(needle) ||
        (c.note ?? "").toLowerCase().includes(needle),
    );
  }
  items.sort((a, b) => b.issuedAt.localeCompare(a.issuedAt) || a.id.localeCompare(b.id));
  const total = items.length;
  const offset = Math.max(0, query.offset ?? 0);
  const limit = Math.min(200, Math.max(1, query.limit ?? 50));
  return { items: items.slice(offset, offset + limit), total, limit, offset };
}