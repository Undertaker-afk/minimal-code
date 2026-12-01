import type { Cents } from "../money";

export type ConnectorKind = "sap" | "netsuite" | "dynamics" | "generic-erp";

export type SyncDirection = "inbound" | "outbound";
export type SyncStatus = "idle" | "running" | "failed" | "completed";
export type EntityKind = "product" | "customer" | "order" | "inventory";

export interface ConnectorConfig {
  id: string;
  kind: ConnectorKind;
  name: string;
  enabled: boolean;
  endpoint: string;
  credentialsRef: string;
  mappings: MappingProfile[];
  conflictPolicy: ConflictPolicy;
  createdAt: string;
  updatedAt: string;
}

export interface MappingProfile {
  entity: EntityKind;
  fields: Record<string, string>;
  keyFields: string[];
  ignoredFields: string[];
}

export type ConflictPolicy =
  | { mode: "source_wins" }
  | { mode: "target_wins" }
  | { mode: "manual_review" }
  | { mode: "merge"; prefer: "source" | "target"; fields?: string[] };

export interface SyncCursor {
  connectorId: string;
  entity: EntityKind;
  direction: SyncDirection;
  token: string;
  watermark: string;
  lastCount: number;
  updatedAt: string;
}

export type ChangeKind = "created" | "updated" | "deleted" | "unchanged";

export interface ChangeDetectionResult {
  kind: ChangeKind;
  entity: EntityKind;
  sourceId: string;
  previousHash?: string;
  currentHash: string;
  changedFields: string[];
}

export interface ChangeFingerprint {
  entity: EntityKind;
  sourceId: string;
  hash: string;
  version: number;
  capturedAt: string;
}

export interface ConflictRecord {
  id: string;
  connectorId: string;
  entity: EntityKind;
  sourceId: string;
  localId?: string;
  policy: ConflictPolicy;
  sourcePayload: Record<string, unknown>;
  targetPayload: Record<string, unknown>;
  differingFields: string[];
  status: "open" | "resolved_source" | "resolved_target" | "resolved_merged";
  resolution?: ConflictResolution;
  createdAt: string;
  resolvedAt?: string;
}

export interface ConflictResolution {
  resolvedBy: string;
  note?: string;
  mergedPayload?: Record<string, unknown>;
}

export interface SyncRun {
  id: string;
  connectorId: string;
  entity: EntityKind;
  direction: SyncDirection;
  status: SyncStatus;
  startedAt: string;
  finishedAt?: string;
  cursorBefore?: string;
  cursorAfter?: string;
  stats: SyncStats;
  issues: ImportIssue[];
}

export interface SyncStats {
  scanned: number;
  created: number;
  updated: number;
  deleted: number;
  unchanged: number;
  conflicts: number;
  failed: number;
}

export interface ImportIssue {
  severity: "warning" | "error";
  code: string;
  message: string;
  entity?: EntityKind;
  sourceId?: string;
  field?: string;
  detail?: Record<string, unknown>;
}

export interface ConnectorSummary {
  id: string;
  name: string;
  kind: ConnectorKind;
  enabled: boolean;
  cursorCount: number;
  openConflicts: number;
  lastRun?: { id: string; status: SyncStatus; finishedAt?: string };
}

export interface SyncBatch {
  connectorId: string;
  entity: EntityKind;
  direction: SyncDirection;
  records: Record<string, unknown>[];
  idempotencyKey?: string;
  cursorToken?: string;
}

export interface SyncBatchResult {
  runId: string;
  idempotencyKey?: string;
  replayed: boolean;
  stats: SyncStats;
  issues: ImportIssue[];
  conflicts: ConflictRecord[];
}
