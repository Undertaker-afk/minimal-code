import type { ConflictPolicy, ConflictRecord, ConflictResolution, EntityKind, ImportIssue } from "./types";
import { diffFields } from "./hash";

export class ConflictStore {
  private readonly records = new Map<string, ConflictRecord>();
  private next = 1;

  create(input: {
    connectorId: string;
    entity: EntityKind;
    sourceId: string;
    localId?: string;
    policy: ConflictPolicy;
    sourcePayload: Record<string, unknown>;
    targetPayload: Record<string, unknown>;
    createdAt: string;
  }): ConflictRecord {
    const differingFields = diffFields(input.sourcePayload, input.targetPayload);
    const rec: ConflictRecord = {
      id: `conf_${this.next++}`,
      connectorId: input.connectorId,
      entity: input.entity,
      sourceId: input.sourceId,
      localId: input.localId,
      policy: input.policy,
      sourcePayload: input.sourcePayload,
      targetPayload: input.targetPayload,
      differingFields,
      status: "open",
      createdAt: input.createdAt,
    };
    this.records.set(rec.id, rec);
    return rec;
  }

  get(id: string): ConflictRecord | undefined {
    return this.records.get(id);
  }

  list(filter?: { connectorId?: string; status?: ConflictRecord["status"]; entity?: EntityKind }): ConflictRecord[] {
    let items = [...this.records.values()];
    if (filter?.connectorId) items = items.filter((r) => r.connectorId === filter.connectorId);
    if (filter?.status) items = items.filter((r) => r.status === filter.status);
    if (filter?.entity) items = items.filter((r) => r.entity === filter.entity);
    return items;
  }

  resolve(id: string, resolution: ConflictResolution, resolvedAt: string): ConflictRecord | undefined {
    const rec = this.records.get(id);
    if (!rec || rec.status !== "open") return undefined;
    const status = resolution.mergedPayload
      ? "resolved_merged"
      : rec.policy.mode === "target_wins"
        ? "resolved_target"
        : "resolved_source";
    const updated: ConflictRecord = { ...rec, status, resolution, resolvedAt };
    this.records.set(id, updated);
    return updated;
  }

  openCount(connectorId: string): number {
    let n = 0;
    for (const r of this.records.values()) if (r.connectorId === connectorId && r.status === "open") n++;
    return n;
  }
}

export interface ApplyResult {
  applied: Record<string, unknown>;
  conflict?: ConflictRecord;
  issue?: ImportIssue;
}

/**
 * Apply conflict policy between source (inbound/remote) and target (local/existing).
 * Returns the payload to persist and, when manual review is required, a conflict record.
 */
export function applyConflictPolicy(
  store: ConflictStore,
  input: {
    connectorId: string;
    entity: EntityKind;
    sourceId: string;
    localId?: string;
    policy: ConflictPolicy;
    sourcePayload: Record<string, unknown>;
    targetPayload: Record<string, unknown>;
    createdAt: string;
  },
): ApplyResult {
  const differing = diffFields(input.sourcePayload, input.targetPayload);
  if (differing.length === 0) {
    return { applied: input.targetPayload };
  }

  switch (input.policy.mode) {
    case "source_wins":
      return { applied: { ...input.targetPayload, ...input.sourcePayload } };
    case "target_wins":
      return { applied: { ...input.targetPayload } };
    case "merge": {
      const merged = { ...input.targetPayload };
      const prefer = input.policy.prefer;
      const fields = input.policy.fields?.length ? new Set(input.policy.fields) : null;
      for (const f of differing) {
        if (fields && !fields.has(f)) continue;
        if (prefer === "source") merged[f] = input.sourcePayload[f];
        // prefer target: keep target value (already there)
      }
      return { applied: merged };
    }
    case "manual_review": {
      const conflict = store.create(input);
      return {
        applied: input.targetPayload,
        conflict,
        issue: {
          severity: "warning",
          code: "conflict_manual_review",
          message: `conflict on ${input.entity}:${input.sourceId} requires manual review`,
          entity: input.entity,
          sourceId: input.sourceId,
          detail: { conflictId: conflict.id, differingFields: differing },
        },
      };
    }
  }
}
