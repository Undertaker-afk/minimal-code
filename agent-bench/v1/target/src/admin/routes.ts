import { readBody, readJson } from "../http/body";
import type { Role } from "../http/context";
import { requireRole } from "../http/guards";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import { paginate, pageRequest } from "../util/pagination";
import { DomainError } from "../util/result";
import { array, boolean, int, literal, object, optional } from "../util/schema";
import type { AuditLog } from "./audit-log";
import type { FlagService } from "./flags";
import type { SettingsStore } from "./settings";

const flagBody = object({
  enabled: boolean(),
  rollout: optional(int({ min: 0, max: 100 })),
  roles: optional(array(literal<Role>("customer", "staff", "admin"))),
});

function dateParam(q: URLSearchParams, name: string): Date | undefined {
  const raw = q.get(name);
  if (!raw) return undefined;
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) throw DomainError.invalid(`${name} must be an ISO date or timestamp`);
  return d;
}

export function registerAdminRoutes(router: Router, s: { audit: AuditLog; flags: FlagService; settings: SettingsStore }): void {
  router.get("/api/flags", (ctx) => {
    const subject = { id: ctx.principal?.userId ?? (ctx.query.get("subject") || undefined), role: ctx.principal?.role };
    return json({ flags: s.flags.evaluateAll(subject) });
  });

  router.get("/api/settings/public", () => json(s.settings.publicView()));

  router.get("/api/admin/flags", (ctx) => {
    requireRole(ctx, "staff");
    return json({ flags: s.flags.list() });
  });

  router.put("/api/admin/flags/:key", async (ctx) => {
    const actor = requireRole(ctx, "admin");
    const body = await readBody(ctx, flagBody);
    return json(s.flags.set(ctx.params.key, body, actor.email));
  });

  router.get("/api/admin/settings", (ctx) => {
    requireRole(ctx, "staff");
    return json({ settings: s.settings.all() });
  });

  router.patch("/api/admin/settings", async (ctx) => {
    const actor = requireRole(ctx, "admin");
    const body = await readJson(ctx);
    if (typeof body !== "object" || body === null || Array.isArray(body)) throw DomainError.invalid("body must be an object of setting values");
    return json({ settings: s.settings.update(body as Record<string, unknown>, actor.email) });
  });

  router.get("/api/admin/audit", (ctx) => {
    requireRole(ctx, "staff");
    const q = ctx.query;
    const entries = s.audit.query({
      actor: q.get("actor") || undefined,
      action: q.get("action") || undefined,
      from: dateParam(q, "from"),
      to: dateParam(q, "to"),
    });
    return json(paginate(entries, pageRequest(q, { limit: 50, max: 500 })));
  });
}
