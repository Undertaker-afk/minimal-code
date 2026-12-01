import type { GiftCard, LedgerEntry } from "./types";
import { DomainError } from "../util/result";

export const GIFT_CARD_CSV_HEADERS = [
  "id",
  "code",
  "initialBalance",
  "balance",
  "currency",
  "status",
  "purchaserEmail",
  "recipientEmail",
  "note",
  "issuedAt",
  "expiresAt",
  "lastActivityAt",
  "voidedAt",
  "voidReason",
] as const;

export type GiftCardCsvHeader = (typeof GIFT_CARD_CSV_HEADERS)[number];

export function giftCardToCsvRow(card: GiftCard): string[] {
  return [
    card.id,
    card.code,
    String(card.initialBalance),
    String(card.balance),
    card.currency,
    card.status,
    card.purchaserEmail ?? "",
    card.recipientEmail ?? "",
    escapeCsvField(card.note ?? ""),
    card.issuedAt,
    card.expiresAt ?? "",
    card.lastActivityAt,
    card.voidedAt ?? "",
    escapeCsvField(card.voidReason ?? ""),
  ];
}

export function renderGiftCardCsv(cards: GiftCard[]): string {
  const lines = [GIFT_CARD_CSV_HEADERS.join(",")];
  for (const c of cards) lines.push(giftCardToCsvRow(c).map(csvCell).join(","));
  return lines.join("\n");
}

export function parseGiftCardCsv(text: string): Record<string, string>[] {
  const lines = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n").split("\n").filter((l) => l.length > 0);
  if (lines.length === 0) return [];
  const headers = splitCsvLine(lines[0]!);
  const rows: Record<string, string>[] = [];
  for (let i = 1; i < lines.length; i++) {
    const cols = splitCsvLine(lines[i]!);
    const row: Record<string, string> = {};
    for (let j = 0; j < headers.length; j++) row[headers[j]!] = cols[j] ?? "";
    rows.push(row);
  }
  return rows;
}

export function csvCell(value: string): string {
  if (value.includes(",") || value.includes('"') || value.includes("\n")) {
    return `"${value.replace(/"/g, '""')}"`;
  }
  return value;
}

export function escapeCsvField(value: string): string {
  return value.replace(/\r?\n/g, " ").trim();
}

export function splitCsvLine(line: string): string[] {
  const out: string[] = [];
  let cur = "";
  let inQuotes = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i]!;
    if (inQuotes) {
      if (ch === '"' && line[i + 1] === '"') {
        cur += '"';
        i++;
      } else if (ch === '"') {
        inQuotes = false;
      } else {
        cur += ch;
      }
    } else if (ch === '"') {
      inQuotes = true;
    } else if (ch === ",") {
      out.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  out.push(cur);
  return out;
}

export const LEDGER_CSV_HEADERS = ["id", "cardId", "kind", "amount", "balanceAfter", "reference", "note", "at"] as const;

export function ledgerEntryToCsvRow(e: LedgerEntry): string[] {
  return [e.id, e.cardId, e.kind, String(e.amount), String(e.balanceAfter), e.reference ?? "", escapeCsvField(e.note ?? ""), e.at];
}

export function renderLedgerCsv(entries: LedgerEntry[]): string {
  const lines = [LEDGER_CSV_HEADERS.join(",")];
  for (const e of entries) lines.push(ledgerEntryToCsvRow(e).map(csvCell).join(","));
  return lines.join("\n");
}
