import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import type { PointsEntry, PointsEntryKind } from "./types";

export class PointsLedger {
  private readonly entries: PointsEntry[] = [];
  private readonly ids = new IdSequence("ple");

  append(input: {
    accountId: string;
    customerId: string;
    kind: PointsEntryKind;
    delta: number;
    balanceAfter: number;
    orderId?: string;
    reference?: string;
    note?: string;
    at: string;
    expiresAt?: string;
  }): PointsEntry {
    const entry: PointsEntry = {
      id: this.ids.take(),
      accountId: input.accountId,
      customerId: input.customerId,
      kind: input.kind,
      delta: input.delta,
      balanceAfter: input.balanceAfter,
      orderId: input.orderId,
      reference: input.reference,
      note: input.note,
      at: input.at,
      expiresAt: input.expiresAt,
    };
    this.entries.push(entry);
    return { ...entry };
  }

  forAccount(accountId: string): PointsEntry[] {
    return this.entries
      .filter((e) => e.accountId === accountId)
      .map((e) => ({ ...e }))
      .sort((a, b) => a.at.localeCompare(b.at) || a.id.localeCompare(b.id));
  }

  all(): PointsEntry[] {
    return this.entries.map((e) => ({ ...e }));
  }

  expiredEntries(now: string, accountId: string): PointsEntry[] {
    return this.forAccount(accountId).filter(
      (e) => e.kind === "earn" && e.delta > 0 && e.expiresAt !== undefined && e.expiresAt <= now,
    );
  }
}
