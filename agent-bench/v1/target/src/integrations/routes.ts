import { readJson } from "../http/body";
import { DomainError } from "../util/result";
import type { Router } from "../http/router";
import { json, created } from "../http/respond";
import type { IntegrationsService } from "./service";
import type { ConflictPolicy, EntityKind, SyncDirection } from "./types";

export function registerIntegrationsRoutes(router: Router, svc: IntegrationsService): void {
  router.post("/api/integrations/connectors", async (ctx) => {
    const raw: any = await readJson(ctx);
    if (typeof raw !== "object" || Array.isArray(raw) || !raw.kind) {
      throw new DomainError("invalid", "connector data invalid");
    }
    const kind: any = raw.kind;
    const modeRaw = typeof raw.conflictPolicy?.mode === "string" ? raw.conflictPolicy.mode : "target_wins";
    let conflictPolicy: ConflictPolicy;
    if (modeRaw === "merge") {
      const prefer = raw.conflictPolicy?.prefer === "target" ? "target" : "source";
      const fields = Array.isArray(raw.conflictPolicy?.fields)
        ? raw.conflictPolicy.fields.filter((f: unknown): f is string => typeof f === "string")
        : undefined;
      conflictPolicy = { mode: "merge", prefer, ...(fields?.length ? { fields } : {}) };
    } else if (modeRaw === "source_wins" || modeRaw === "target_wins" || modeRaw === "manual_review") {
      conflictPolicy = { mode: modeRaw };
    } else {
      conflictPolicy = { mode: "target_wins" };
    }
    const cfg: any = {
      id: raw.id ?? `conn_${Date.now()}`,
      kind,
      name: String(raw.name ?? "unnamed"),
      enabled: raw.enabled ?? true,
      endpoint: String(raw.endpoint ?? ""),
      credentialsRef: String(raw.credentialsRef ?? ""),
      conflictPolicy,
    };
    if (raw.mappings && Array.isArray(raw.mappings)) cfg.mappings = raw.mappings;
    svc.registerConnector(cfg);
    return created(cfg);
  });

  router.get("/api/integrations/connectors", () => {
    return json({ connectors: svc.summaries() });
  });

  router.get("/api/integrations/connectors/:id", (ctx) => {
    const cfg = svc.getConnector(ctx.params.id);
    if (!cfg) throw new DomainError("not_found", `connector not found: ${ctx.params.id}`);
    return json(cfg);
  });

  router.put("/api/integrations/connectors/:id", async (ctx) => {
    const raw: any = await readJson(ctx);
    const kind: any = raw?.kind ?? svc.getConnector(ctx.params.id)?.kind;
    return json(svc.updateConnector(ctx.params.id, {
      kind,
      name: raw?.name,
      enabled: raw?.enabled,
      endpoint: raw?.endpoint,
      credentialsRef: raw?.credentialsRef,
    } as any));
  });

  router.delete("/api/integrations/connectors/:id", (ctx) => {
    const removed = svc.removeConnector(ctx.params.id);
    if (!removed) throw new DomainError("not_found", `connector not found: ${ctx.params.id}`);
    return json({ deleted: true, id: ctx.params.id });
  });

  // cursors
  router.put("/api/integrations/connectors/:id/cursors", async (ctx) => {
    const raw: any = await readJson(ctx);
    if (raw.connectorId !== ctx.params.id) {
      throw new DomainError("invalid", "connectorId must match path");
    }
    const cursor: any = {
      connectorId: raw.connectorId,
      entity: raw.entity ?? "product",
      direction: raw.direction ?? "inbound",
      token: raw.token ?? "",
      watermark: raw.watermark ?? new Date().toISOString(),
      lastCount: typeof raw.lastCount === "number" ? raw.lastCount : 0,
      updatedAt: raw.updatedAt ?? new Date().toISOString(),
    };
    svc.setCursor(cursor);
    return json({ ok: true });
  });

  router.get("/api/integrations/connectors/:id/cursors", (ctx) => {
    svc.requireConnector(ctx.params.id);
    return json({ cursors: svc.listCursors(ctx.params.id) });
  });

  // sync batch
  router.post("/api/integrations/sync", async (ctx) => {
    const raw: any = await readJson(ctx);
    if (typeof raw !== "object" || Array.isArray(raw) || !raw.connectorId || !raw.entity) {
      throw new DomainError("invalid", "sync batch data invalid");
    }
    const batch: any = {
      connectorId: raw.connectorId,
      entity: raw.entity,
      direction: raw.direction ?? "inbound",
      records: Array.isArray(raw.records) ? raw.records : [],
      idempotencyKey: raw.idempotencyKey ?? undefined,
      cursorToken: raw.cursorToken ?? undefined,
    };
    const result = await svc.runBatch(batch);
    return json(result, result.replayed ? 200 : 201);
  });

  router.get("/api/integrations/runs", (ctx) => {
    const connectorId = ctx.query.get("connectorId") ?? undefined;
    return json({ runs: svc.listRuns(connectorId) });
  });

  router.get("/api/integrations/runs/:id", (ctx) => {
    const run = svc.getRun(ctx.params.id);
    if (!run) throw new DomainError("not_found", `run not found: ${ctx.params.id}`);
    return json(run);
  });

  // conflicts
  router.get("/api/integrations/conflicts", (ctx) => {
    const connectorId = ctx.query.get("connectorId") ?? undefined;
    const status = ctx.query.get("status") ?? undefined;
    const validStatus = status === "open" || status === "resolved_source" || status === "resolved_target" || status === "resolved_merged" ? status : undefined;
    return json({ conflicts: svc.listConflicts({ connectorId, status: validStatus }) });
  });

  router.get("/api/integrations/conflicts/:id", (ctx) => {
    const c = svc.getConflict(ctx.params.id);
    if (!c) throw new DomainError("not_found", `conflict not found: ${ctx.params.id}`);
    return json(c);
  });

  router.post("/api/integrations/conflicts/:id/resolve", async (ctx) => {
    const raw: any = await readJson(ctx);
    const result = svc.resolveConflict(ctx.params.id, {
      resolvedBy: String(raw.resolvedBy ?? "system"),
      note: raw.note ?? undefined,
      mergedPayload: raw.mergedPayload ?? undefined,
    });
    return json(result);
  });
}
