import { DomainError } from "../util/result";
import type { GiftCard, GiftCardFilters, LedgerEntry } from "./types";

export class GiftCardRepository {
  private readonly cards = new Map<string, GiftCard>();
  private readonly byCode = new Map<string, string>();
  private readonly ledger: LedgerEntry[] = [];

  save(card: GiftCard): void {
    this.cards.set(card.id, { ...card });
    this.byCode.set(card.code, card.id);
  }

  findById(id: string): GiftCard | undefined {
    const card = this.cards.get(id);
    return card ? { ...card } : undefined;
  }

  findByCode(code: string): GiftCard | undefined {
    const id = this.byCode.get(code);
    return id ? this.findById(id) : undefined;
  }

  all(): GiftCard[] {
    return [...this.cards.values()].map((c) => ({ ...c }));
  }

  filter(filters: GiftCardFilters): GiftCard[] {
    let items = this.all();
    if (filters.status) items = items.filter((c) => c.status === filters.status);
    if (filters.purchaserEmail) {
      const needle = filters.purchaserEmail.trim().toLowerCase();
      items = items.filter((c) => c.purchaserEmail === needle);
    }
    if (filters.recipientEmail) {
      const needle = filters.recipientEmail.trim().toLowerCase();
      items = items.filter((c) => c.recipientEmail === needle);
    }
    return items.sort((a, b) => a.issuedAt.localeCompare(b.issuedAt) || a.id.localeCompare(b.id));
  }

  appendEntry(entry: LedgerEntry): void {
    this.ledger.push({ ...entry });
  }

  ledgerFor(cardId: string): LedgerEntry[] {
    return this.ledger
      .filter((e) => e.cardId === cardId)
      .map((e) => ({ ...e }))
      .sort((a, b) => a.at.localeCompare(b.at) || a.id.localeCompare(b.id));
  }

  allLedger(): LedgerEntry[] {
    return this.ledger.map((e) => ({ ...e }));
  }
}
