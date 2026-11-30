import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { json } from "../http/respond";
import { readJson } from "../http/body";
import { DomainError } from "../util/result";
import type { FiledropsService } from "./service";
import type { DropSpec } from "./types";

export function registerFiledropsRoutes(router: Router, svc: FiledropsService): void {
  /** GET /api/filedrops - list all drop specs */
  router.get("/api/filedrops", () => {
    return json({ drops: svc.listSpecs().map(s => ({ name: s.name, source: s.source, localPath: s.localPath })) });
  });

  /** GET /api/filedrops/stats - summary stats */
  router.get("/api/filedrops/stats", () => {
    return json(svc.getStats());
  });

  /** GET /api/filedrops/runs - list runs */
  router.get("/api/filedrops/runs", (ctx) => {
    const dropId = ctx.query.get("dropId") ?? undefined;
    return json({ runs: svc.listRuns(dropId) });
  });

  /** GET /api/filedrops/runs/:id - get a run */
  router.get("/api/filedrops/runs/:id", (ctx) => {
    const run = svc.getRun(ctx.params.id);
    if (!run) throw DomainError.notFound("run", ctx.params.id);
    return json(run);
  });

  /** POST /api/filedrops - register a drop spec */
  router.post("/api/filedrops", async (ctx) => {
    const body = await readJson(ctx) as any;
    const id = body.id ?? body.name ?? `drop_${Date.now()}`;
    svc.registerSpec(id, body as DropSpec);
    return json({ id, status: "registered" }, 201);
  });

  /** GET /api/filedrops/:id - get drop spec */
  router.get("/api/filedrops/:id", (ctx) => {
    const spec = svc.getSpec(ctx.params.id);
    if (!spec) throw DomainError.notFound("drop", ctx.params.id);
    return json(spec);
  });

  /** POST /api/filedrops/:id/run - execute a drop */
  router.post("/api/filedrops/:id/run", async (ctx) => {
    const run = await svc.executeDrop(ctx.params.id);
    return json(run);
  });
}
