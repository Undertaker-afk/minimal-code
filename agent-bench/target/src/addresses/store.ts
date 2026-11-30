import { nowIso, type Platform } from "../platform/platform";
import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import { addressFingerprint, normalizeAddress } from "./normalize";
import type { AddressInput, NormalizedAddress } from "./types";

export interface StoredAddress extends NormalizedAddress {
  id: string;
  createdAt: string;
  updatedAt: string;
}

export class AddressStore {
  private readonly ids = new IdSequence("adr");
  private readonly byId = new Map<string, StoredAddress>();
  private readonly byFingerprint = new Map<string, string>(); // fingerprint -> id

  constructor(private readonly p: Platform) {}

  create(input: AddressInput): StoredAddress {
    const normalized = normalizeAddress(input, this.p.clock.now());
    const fp = normalized.fingerprint;
    const existingId = this.byFingerprint.get(fp);
    if (existingId) {
      const existing = this.byId.get(existingId)!;
      return { ...existing };
    }
    const now = nowIso(this.p);
    const rec: StoredAddress = {
      ...normalized,
      id: this.ids.take(),
      createdAt: now,
      updatedAt: now,
    };
    this.byId.set(rec.id, rec);
    this.byFingerprint.set(fp, rec.id);
    return { ...rec };
  }

  get(id: string): StoredAddress {
    const rec = this.byId.get(id);
    if (!rec) throw DomainError.notFound("address", id);
    return { ...rec };
  }

  update(id: string, patch: Partial<AddressInput>): StoredAddress {
    const current = this.byId.get(id);
    if (!current) throw DomainError.notFound("address", id);
    const merged: AddressInput = {
      name: patch.name ?? current.name,
      line1: patch.line1 ?? current.line1,
      line2: patch.line2 !== undefined ? patch.line2 : current.line2,
      city: patch.city ?? current.city,
      postalCode: patch.postalCode ?? current.postalCode,
      country: patch.country ?? current.country,
      isDefault: patch.isDefault ?? current.isDefault,
    };
    const normalized = normalizeAddress(merged, this.p.clock.now());
    // if fingerprint changed, update dedup index
    if (normalized.fingerprint !== current.fingerprint) {
      this.byFingerprint.delete(current.fingerprint);
      const clash = this.byFingerprint.get(normalized.fingerprint);
      if (clash && clash !== id) throw DomainError.conflict("address duplicates existing record");
      this.byFingerprint.set(normalized.fingerprint, id);
    }
    const next: StoredAddress = { ...current, ...normalized, updatedAt: nowIso(this.p) };
    this.byId.set(id, next);
    return { ...next };
  }

  list(): StoredAddress[] {
    return [...this.byId.values()].map((r) => ({ ...r }));
  }

  remove(id: string): void {
    const rec = this.byId.get(id);
    if (!rec) throw DomainError.notFound("address", id);
    this.byId.delete(id);
    this.byFingerprint.delete(rec.fingerprint);
  }

  findByFingerprint(fp: string): StoredAddress | undefined {
    const id = this.byFingerprint.get(fp);
    return id ? { ...this.byId.get(id)! } : undefined;
  }
}