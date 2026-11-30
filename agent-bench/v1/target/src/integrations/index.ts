import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { createIntegrationsState, IntegrationsService } from "./service";
import { registerIntegrationsRoutes } from "./routes";

export type {
  ChangeDetectionResult,
  ChangeFingerprint,
  ChangeKind,
  ConflictPolicy,
  ConflictRecord,
  ConflictResolution,
  ConnectorConfig,
  ConnectorKind,
  ConnectorSummary,
  EntityKind,
  ImportIssue,
  MappingProfile,
  SyncBatch,
  SyncBatchResult,
  SyncCursor,
  SyncDirection,
  SyncRun,
  SyncStats,
  SyncStatus,
} from "./types";
export { applyConflictPolicy, ConflictStore } from "./conflicts";
export { CursorStore } from "./cursors";
export { commitFingerprint, detectChange, InMemoryFingerprintStore } from "./change-detection";
export { diffFields, hashPayload, stableStringify } from "./hash";
export { extractKey, mapInbound, mapOutbound, profileFor } from "./mapper";
export { createIntegrationsState, IntegrationsService } from "./service";
export type { IntegrationsState } from "./service";

export interface IntegrationsModule {
  name: string;
  service: IntegrationsService;
  register(router: Router): void;
}

export function createIntegrationsModule(platform?: Platform): IntegrationsModule {
  const state = createIntegrationsState();
  const service = new IntegrationsService(state, platform);
  return {
    name: "integrations",
    service,
    register(router) {
      registerIntegrationsRoutes(router, service);
    },
  };
}
