import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createPlatform } from "../../src/platform/platform";
import { Router } from "../../src/http/router";
import { createIntegrationsModule } from "../../src/integrations";
import type { ConnectorConfig } from "../../src/integrations";

function mkConnector(overrides: Partial<ConnectorConfig> = {}): ConnectorConfig {
  return {
    id: "erp-1",
    kind: "sap",
    name: "SAP",
    enabled: true,
    endpoint: "https://sap.example.test",
    credentialsRef: "vault:sap",
    mappings: [
      {
        entity: "product",
        fields: { MATNR: "sku", MAKTX: "name", PRICE: "price" },
        keyFields: ["sku"],
        ignoredFields: [],
      },
    ],
    conflictPolicy: { mode: "source_wins" },
    createdAt: "2026-01-01T00:00:00.000Z",
    updatedAt: "2026-01-01T00:00:00.000Z",
    ...overrides,
  };
}

describe("integrations service", () => {
  test("registers connector and exposes summary", () => {
    const mod = createIntegrationsModule();
    const cfg = mod.service.registerConnector(mkConnector());
    expect(cfg.id).toBe("erp-1");
    expect(mod.service.getConnector("erp-1")?.name).toBe("SAP");
    const summaries = mod.service.summaries();
    expect(summaries).toHaveLength(1);
    expect(summaries[0].openConflicts).toBe(0);
    expect(summaries[0].cursorCount).toBe(0);
  });

  test("runBatch creates records and is idempotent by key", async () => {
    const mod = createIntegrationsModule();
    mod.service.registerConnector(mkConnector());
    const batch = {
      connectorId: "erp-1",
      entity: "product" as const,
      direction: "inbound" as const,
      records: [
        { MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 },
        { MATNR: "SKU-2", MAKTX: "Gadget", PRICE: 200 },
      ],
      idempotencyKey: "batch-1",
    };
    const r1 = await mod.service.runBatch(batch);
    expect(r1.replayed).toBe(false);
    expect(r1.stats.scanned).toBe(2);
    expect(r1.stats.created).toBe(2);
    expect(r1.stats.updated).toBe(0);

    const r2 = await mod.service.runBatch(batch);
    expect(r2.replayed).toBe(true);
    expect(r2.runId).toBe(r1.runId);
  });

  test("change detection marks unchanged records", async () => {
    const mod = createIntegrationsModule();
    mod.service.registerConnector(mkConnector());
    const batch = {
      connectorId: "erp-1",
      entity: "product" as const,
      direction: "inbound" as const,
      records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }],
    };
    const r1 = await mod.service.runBatch(batch);
    expect(r1.stats.created).toBe(1);
    const r2 = await mod.service.runBatch({ ...batch, records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }] });
    expect(r2.stats.unchanged).toBe(1);
    expect(r2.stats.updated).toBe(0);
  });

  test("change detection updates when hash differs", async () => {
    const mod = createIntegrationsModule();
    mod.service.registerConnector(mkConnector());
    await mod.service.runBatch({
      connectorId: "erp-1",
      entity: "product" as const,
      direction: "inbound" as const,
      records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }],
    });
    const r2 = await mod.service.runBatch({
      connectorId: "erp-1",
      entity: "product" as const,
      direction: "inbound" as const,
      records: [{ MATNR: "SKU-1", MAKTX: "Widget Pro", PRICE: 150 }],
    });
    expect(r2.stats.updated).toBe(1);
    expect(r2.stats.unchanged).toBe(0);
  });

  test("manual_review conflict creates conflict record and does not overwrite", async () => {
    const mod = createIntegrationsModule();
    mod.service.registerConnector(mkConnector({ conflictPolicy: { mode: "manual_review" } }));
    await mod.service.runBatch({
      connectorId: "erp-1",
      entity: "product" as const,
      direction: "inbound" as const,
      records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }],
    });
    const r2 = await mod.service.runBatch({
      connectorId: "erp-1",
      entity: "product" as const,
      direction: "inbound" as const,
      records: [{ MATNR: "SKU-1", MAKTX: "Widget Pro", PRICE: 150 }],
    });
    expect(r2.stats.conflicts).toBe(1);
    expect(r2.conflicts).toHaveLength(1);
    expect(r2.conflicts[0].status).toBe("open");
    expect(r2.conflicts[0].differingFields.length).toBeGreaterThan(0);
    expect(mod.service.listConflicts({ connectorId: "erp-1", status: "open" })).toHaveLength(1);
  });

  test("resolve conflict marks it resolved", async () => {
    const mod = createIntegrationsModule();
    mod.service.registerConnector(mkConnector({ conflictPolicy: { mode: "manual_review" } }));
    await mod.service.runBatch({
      connectorId: "erp-1", entity: "product", direction: "inbound",
      records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }],
    });
    const r2 = await mod.service.runBatch({
      connectorId: "erp-1", entity: "product", direction: "inbound",
      records: [{ MATNR: "SKU-1", MAKTX: "Widget Pro", PRICE: 150 }],
    });
    const conflictId = r2.conflicts[0].id;
    const resolved = mod.service.resolveConflict(conflictId, { resolvedBy: "admin", note: "take source" });
    expect(resolved.status).toBe("resolved_source");
    expect(mod.service.listConflicts({ status: "open" })).toHaveLength(0);
  });

  test("cursor advances after batch", async () => {
    const mod = createIntegrationsModule();
    mod.service.registerConnector(mkConnector());
    await mod.service.runBatch({
      connectorId: "erp-1",
      entity: "product",
      direction: "inbound",
      records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }],
      cursorToken: "tok-1",
    });
    const cursor = mod.service.getCursor("erp-1", "product", "inbound");
    expect(cursor).toBeDefined();
    expect(cursor!.token).toBe("tok-1");
    expect(cursor!.lastCount).toBe(1);
  });
});

describe("integrations routes", () => {
  test("register connector and sync via http", async () => {
    const mod = createIntegrationsModule();
    const router = new Router();
    mod.register(router);
    const p = createPlatform(createDeps());

    const mkReq = (method: string, path: string, body?: unknown) => {
      const req = new Request(`http://test${path}`, {
        method,
        headers: body ? { "content-type": "application/json" } : {},
        body: body ? JSON.stringify(body) : undefined,
      });
      return { req, url: new URL(req.url), query: new URL(req.url).searchParams, deps: p.deps, requestId: "t" };
    };

    const createRes = await router.handle(mkReq("POST", "/api/integrations/connectors", mkConnector()));
    expect(createRes?.status).toBe(201);

    const listRes = await router.handle(mkReq("GET", "/api/integrations/connectors"));
    expect(listRes?.status).toBe(200);
    const listBody = await listRes!.json() as any;
    expect(listBody.connectors).toHaveLength(1);

    const syncRes = await router.handle(mkReq("POST", "/api/integrations/sync", {
      connectorId: "erp-1",
      entity: "product",
      direction: "inbound",
      records: [{ MATNR: "SKU-1", MAKTX: "Widget", PRICE: 100 }],
    }));
    expect(syncRes?.status).toBe(201);
    const syncBody = await syncRes!.json() as any;
    expect(syncBody.stats.created).toBe(1);

    const runRes = await router.handle(mkReq("GET", `/api/integrations/runs/${syncBody.runId}`));
    expect(runRes?.status).toBe(200);
  });
});
