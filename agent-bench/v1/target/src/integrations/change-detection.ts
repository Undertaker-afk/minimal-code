import type { ChangeDetectionResult, ChangeFingerprint, ChangeKind, EntityKind } from "./types";
import { diffFields, hashPayload } from "./hash";

export interface FingerprintStore {
  get(entity: EntityKind, sourceId: string): ChangeFingerprint | undefined;
  put(fp: ChangeFingerprint): void;
  delete(entity: EntityKind, sourceId: string): boolean;
  list(entity?: EntityKind): ChangeFingerprint[];
}

export class InMemoryFingerprintStore implements FingerprintStore {
  private readonly map = new Map<string, ChangeFingerprint>();
  private key(entity: EntityKind, sourceId: string): string {
    return `${entity}\u0000${sourceId}`;
  }
  get(entity: EntityKind, sourceId: string): ChangeFingerprint | undefined {
    return this.map.get(this.key(entity, sourceId));
  }
  put(fp: ChangeFingerprint): void {
    this.map.set(this.key(fp.entity, fp.sourceId), fp);
  }
  delete(entity: EntityKind, sourceId: string): boolean {
    return this.map.delete(this.key(entity, sourceId));
  }
  list(entity?: EntityKind): ChangeFingerprint[] {
    const all = [...this.map.values()];
    return entity ? all.filter((f) => f.entity === entity) : all;
  }
}

/**
 * Detect change kind and changed fields for an inbound record.
 * `normalized` is the local-shaped payload after mapping.
 */
export function detectChange(
  store: FingerprintStore,
  entity: EntityKind,
  sourceId: string,
  normalized: Record<string, unknown>,
  previousPayload?: Record<string, unknown>,
  capturedAt?: string,
): ChangeDetectionResult {
  const currentHash = hashPayload(normalized);
  const prev = store.get(entity, sourceId);

  if (!prev) {
    return {
      kind: "created",
      entity,
      sourceId,
      currentHash,
      changedFields: Object.keys(normalized).sort(),
    };
  }

  if (prev.hash === currentHash) {
    return {
      kind: "unchanged",
      entity,
      sourceId,
      previousHash: prev.hash,
      currentHash,
      changedFields: [],
    };
  }

  const changedFields = previousPayload
    ? diffFields(previousPayload, normalized)
    : diffFields({}, normalized);

  return {
    kind: "updated",
    entity,
    sourceId,
    previousHash: prev.hash,
    currentHash,
    changedFields,
  };
}

export function commitFingerprint(
  store: FingerprintStore,
  entity: EntityKind,
  sourceId: string,
  normalized: Record<string, unknown>,
  capturedAt: string,
): ChangeFingerprint {
  const prev = store.get(entity, sourceId);
  const fp: ChangeFingerprint = {
    entity,
    sourceId,
    hash: hashPayload(normalized),
    version: (prev?.version ?? 0) + 1,
    capturedAt,
  };
  store.put(fp);
  return fp;
}
