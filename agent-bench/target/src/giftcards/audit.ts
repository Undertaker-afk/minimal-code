import type { Cents } from "../money";
import type { GiftCard, LedgerEntry, LedgerEntryKind } from "./types";

export interface GiftCardAuditEvent {
  id: string;
  cardId: string;
  kind: LedgerEntryKind | "created" | "status_changed";
  at: string;
  actor?: string;
  note?: string;
  delta?: Cents;
  balanceAfter?: Cents;
}

export interface GiftCardAuditTrail {
  cardId: string;
  events: GiftCardAuditEvent[];
  openedAt: string;
  closedAt?: string;
}

export function buildAuditTrail(card: GiftCard, ledger: LedgerEntry[]): GiftCardAuditTrail {
  const events: GiftCardAuditEvent[] = [
    {
      id: `${card.id}:created`,
      cardId: card.id,
      kind: "created",
      at: card.issuedAt,
      note: "gift card issued",
      delta: card.initialBalance,
      balanceAfter: card.initialBalance,
    },
  ];
  for (const e of ledger) {
    events.push({
      id: e.id,
      cardId: e.cardId,
      kind: e.kind,
      at: e.at,
      note: e.note,
      delta: e.amount,
      balanceAfter: e.balanceAfter,
    });
  }
  events.sort((a, b) => a.at.localeCompare(b.at) || a.id.localeCompare(b.id));
  const closed = events.find((e) => e.kind === "voided" || e.kind === "expired" || (e.kind === "redeemed" && e.balanceAfter === 0));
  return {
    cardId: card.id,
    events,
    openedAt: card.issuedAt,
    closedAt: closed?.at,
  };
}

export function summarizeAuditTrail(trail: GiftCardAuditTrail): {
  cardId: string;
  eventCount: number;
  totalCredited: Cents;
  totalDebited: Cents;
  net: Cents;
} {
  let totalCredited = 0;
  let totalDebited = 0;
  for (const e of trail.events) {
    if (e.delta === undefined) continue;
    if (e.delta > 0) totalCredited += e.delta;
    if (e.delta < 0) totalDebited += -e.delta;
  }
  return {
    cardId: trail.cardId,
    eventCount: trail.events.length,
    totalCredited: totalCredited as Cents,
    totalDebited: totalDebited as Cents,
    net: (totalCredited - totalDebited) as Cents,
  };
}

export function filterAuditEvents(
  trail: GiftCardAuditTrail,
  opts: { kind?: GiftCardAuditEvent["kind"]; after?: string; before?: string },
): GiftCardAuditEvent[] {
  let events = [...trail.events];
  if (opts.kind) events = events.filter((e) => e.kind === opts.kind);
  if (opts.after) events = events.filter((e) => e.at >= opts.after!);
  if (opts.before) events = events.filter((e) => e.at <= opts.before!);
  return events;
}
