import { DomainError } from "../util/result";
import { TtlMap } from "../util/ttl-map";
import { nowIso, type Platform } from "../platform/platform";
import { applyConflictPolicy, ConflictStore } from "./conflicts";
import { CursorStore } from "./cursors";
import { commitFingerprint, detectChange, InMemoryFingerprintStore } from "./change-detection";
import { extractKey, mapInbound, profileFor } from "./mapper";
import type {
  ConnectorConfig,
  ConnectorSummary,
  ConflictRecord,
  ConflictResolution,
  EntityKind,
  ImportIssue,
  MappingProfile,
  SyncBatch,
  SyncBatchResult,
  SyncCursor,
  SyncDirection,
  SyncRun,
  SyncStats,
} from "./types";

export interface IntegrationsState {
  configs: Map<string, ConnectorConfig>;
  runs: Map<string, SyncRun>;
  cursors: CursorStore;
  fingerprints: InMemoryFingerprintStore;
  conflicts: ConflictStore;
  /** idempotency key -> completed batch result */
  idempotency: TtlMap<string, SyncBatchResult>;
  /** sourceId lookup cache per connector+entity */
  lookupCache: TtlMap<string, Record<string, unknown>>;
  nextRun: number;
}

export function createIntegrationsState(): IntegrationsState {
  return {
    configs: new Map(),
    runs: new Map(),
    cursors: new CursorStore(),
    fingerprints: new InMemoryFingerprintStore(),
    conflicts: new ConflictStore(),
    idempotency: new TtlMap<string, SyncBatchResult>(10 * 60 * 1000),
    lookupCache: new TtlMap<string, Record<string, unknown>>(5 * 60 * 1000),
    nextRun: 1,
  };
}

function emptyStats(): SyncStats {
  return { scanned: 0, created: 0, updated: 0, deleted: 0, unchanged: 0, conflicts: 0, failed: 0 };
}

function normalizeRecord(
  record: Record<string, unknown>,
  profile: MappingProfile | undefined,
): Record<string, unknown> {
  if (!profile) return { ...record };
  return mapInbound(record, profile);
}

export class IntegrationsService {
  constructor(
    private readonly state: IntegrationsState,
    private readonly platform?: Platform,
  ) {}

  private now(): string {
    return this.platform ? nowIso(this.platform) : new Date().toISOString();
  }

  // --- connectors ---
  registerConnector(input: Omit<ConnectorConfig, "createdAt" | "updatedAt"> & { createdAt?: string; updatedAt?: string }): ConnectorConfig {
    const ts = this.now();
    const cfg: ConnectorConfig = {
      ...input,
      createdAt: input.createdAt ?? ts,
      updatedAt: input.updatedAt ?? ts,
    };
    this.state.configs.set(cfg.id, cfg);
    return cfg;
  }

  updateConnector(id: string, patch: Partial<Omit<ConnectorConfig, "id" | "createdAt">>): ConnectorConfig {
    const existing = this.requireConnector(id);
    const cfg: ConnectorConfig = { ...existing, ...patch, id, createdAt: existing.createdAt, updatedAt: this.now() };
    this.state.configs.set(id, cfg);
    return cfg;
  }

  getConnector(id: string): ConnectorConfig | undefined {
    return this.state.configs.get(id);
  }

  requireConnector(id: string): ConnectorConfig {
    const cfg = this.state.configs.get(id);
    if (!cfg) throw new DomainError("not_found", `connector not found: ${id}`);
    return cfg;
  }

  listConnectors(): ConnectorConfig[] {
    return [...this.state.configs.values()];
  }

  removeConnector(id: string): boolean {
    return this.state.configs.delete(id);
  }

  summary(id: string): ConnectorSummary {
    const cfg = this.requireConnector(id);
    const cursorCount = this.state.cursors.list(id).length;
    const openConflicts = this.state.conflicts.openCount(id);
    const runs = [...this.state.runs.values()].filter((r) => r.connectorId === id);
    const last = runs[runs.length - 1];
    return {
      id: cfg.id,
      name: cfg.name,
      kind: cfg.kind,
      enabled: cfg.enabled,
      cursorCount,
      openConflicts,
      lastRun: last ? { id: last.id, status: last.status, finishedAt: last.finishedAt } : undefined,
    };
  }

  summaries(): ConnectorSummary[] {
    return this.listConnectors().map((c) => this.summary(c.id));
  }

  // --- cursors ---
  setCursor(cursor: SyncCursor): void {
    this.state.cursors.set({ ...cursor, updatedAt: cursor.updatedAt || this.now() });
  }

  getCursor(connectorId: string, entity: EntityKind, direction: SyncDirection): SyncCursor | undefined {
    return this.state.cursors.get(connectorId, entity, direction);
  }

  listCursors(connectorId?: string): SyncCursor[] {
    return this.state.cursors.list(connectorId);
  }

  // --- conflicts ---
  listConflicts(filter?: { connectorId?: string; status?: ConflictRecord["status"]; entity?: EntityKind }): ConflictRecord[] {
    return this.state.conflicts.list(filter);
  }

  getConflict(id: string): ConflictRecord | undefined {
    return this.state.conflicts.get(id);
  }

  resolveConflict(id: string, resolution: ConflictResolution): ConflictRecord {
    const resolved = this.state.conflicts.resolve(id, resolution, this.now());
    if (!resolved) throw new DomainError("not_found", `open conflict not found: ${id}`);
    return resolved;
  }

  // --- runs ---
  getRun(id: string): SyncRun | undefined {
    return this.state.runs.get(id);
  }

  listRuns(connectorId?: string): SyncRun[] {
    const all = [...this.state.runs.values()];
    return connectorId ? all.filter((r) => r.connectorId === connectorId) : all;
  }

  // --- sync batch ---
  async runBatch(batch: SyncBatch): Promise<SyncBatchResult> {
    const cfg = this.requireConnector(batch.connectorId);
    if (!cfg.enabled) throw new DomainError("invalid", `connector disabled: ${batch.connectorId}`);

    if (batch.idempotencyKey) {
      const cached = this.state.idempotency.get(batch.idempotencyKey);
      if (cached) return { ...cached, replayed: true };
    }

    const profile = profileFor(cfg.mappings, batch.entity);
    const cursorBefore = this.state.cursors.get(batch.connectorId, batch.entity, batch.direction);
    const runId = `run_${this.state.nextRun++}`;
    const startedAt = this.now();
    const stats = emptyStats();
    const issues: ImportIssue[] = [];
    const conflicts: ConflictRecord[] = [];
    const seenKeys = new Set<string>();

    for (let i = 0; i < batch.records.length; i++) {
      stats.scanned++;
      const raw = batch.records[i];
      if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
        stats.failed++;
        issues.push({
          severity: "error",
          code: "invalid_record",
          message: `record ${i} is not an object`,
          entity: batch.entity,
        });
        continue;
      }
      const record = raw as Record<string, unknown>;

      try {
        const normalized = normalizeRecord(record, profile);
        const sourceId = this.resolveSourceId(record, normalized, profile, i);
        const dedupeKey = `${batch.connectorId}\u0000${batch.entity}\u0000${sourceId}`;
        if (seenKeys.has(dedupeKey)) {
          stats.unchanged++;
          issues.push({
            severity: "warning",
            code: "duplicate_in_batch",
            message: `duplicate sourceId in batch: ${sourceId}`,
            entity: batch.entity,
            sourceId,
          });
          continue;
        }
        seenKeys.add(dedupeKey);

        const prevPayload = this.state.lookupCache.get(dedupeKey);
        const detection = detectChange(
          this.state.fingerprints,
          batch.entity,
          sourceId,
          normalized,
          prevPayload,
          this.now(),
        );

        if (detection.kind === "unchanged") {
          stats.unchanged++;
          continue;
        }

        if (detection.kind === "created") {
          commitFingerprint(this.state.fingerprints, batch.entity, sourceId, normalized, this.now());
          this.state.lookupCache.set(dedupeKey, normalized);
          stats.created++;
          continue;
        }

        // updated: apply conflict policy against existing payload
        const targetPayload = prevPayload ?? {};
        const applied = applyConflictPolicy(this.state.conflicts, {
          connectorId: batch.connectorId,
          entity: batch.entity,
          sourceId,
          policy: cfg.conflictPolicy,
          sourcePayload: normalized,
          targetPayload,
          createdAt: this.now(),
        });

        if (applied.conflict) {
          conflicts.push(applied.conflict);
          stats.conflicts++;
          if (applied.issue) issues.push(applied.issue);
          // do not advance fingerprint on manual review; keep existing
          continue;
        }

        commitFingerprint(this.state.fingerprints, batch.entity, sourceId, applied.applied, this.now());
        this.state.lookupCache.set(dedupeKey, applied.applied);
        stats.updated++;
      } catch (e) {
        stats.failed++;
        const de = e instanceof DomainError ? e : undefined;
        issues.push({
          severity: "error",
          code: de?.kind ?? "sync_error",
          message: e instanceof Error ? e.message : String(e),
          entity: batch.entity,
          detail: de?.issues.length ? { issues: de.issues } : undefined,
        });
      }
    }

    const finishedAt = this.now();
    const status = stats.failed > 0 && stats.created + stats.updated + stats.unchanged === 0 ? "failed" : "completed";
    const cursorAfter = batch.cursorToken ?? cursorBefore?.token ?? String(stats.scanned);

    const run: SyncRun = {
      id: runId,
      connectorId: batch.connectorId,
      entity: batch.entity,
      direction: batch.direction,
      status,
      startedAt,
      finishedAt,
      cursorBefore: cursorBefore?.token,
      cursorAfter,
      stats,
      issues,
    };
    this.state.runs.set(runId, run);

    this.state.cursors.set({
      connectorId: batch.connectorId,
      entity: batch.entity,
      direction: batch.direction,
      token: cursorAfter,
      watermark: finishedAt,
      lastCount: stats.scanned,
      updatedAt: finishedAt,
    });

    const result: SyncBatchResult = {
      runId,
      idempotencyKey: batch.idempotencyKey,
      replayed: false,
      stats,
      issues,
      conflicts,
    };

    if (batch.idempotencyKey) {
      this.state.idempotency.set(batch.idempotencyKey, result);
    }

    return result;
  }

  private resolveSourceId(
    raw: Record<string, unknown>,
    normalized: Record<string, unknown>,
    profile: MappingProfile | undefined,
    index: number,
  ): string {
    if (profile && profile.keyFields.length > 0) {
      // key fields are local names after mapping
      try {
        return extractKey(normalized, profile.keyFields);
      } catch {
        // fall through to heuristics
      }
    }
    const candidate = raw.externalId ?? raw.id ?? raw.sourceId ?? normalized.externalId ?? normalized.id ?? normalized.sourceId;
    if (candidate !== undefined && candidate !== null && candidate !== "") return String(candidate);
    return `row_${index}`;
  }
}
