import { readJson } from "../http/body";
import type { RouteContext } from "../http/context";
import { requireRole } from "../http/guards";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import { addDays, daysBetween, isoDay, parseIsoDay } from "../util/dates";
import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import type { Platform } from "../platform/platform";
import { weeklyCohorts } from "./cohorts";
import type { EventStore } from "./event-store";
import { ingestBatch } from "./ingest";
import { summarize } from "./summary";

const MAX_SUMMARY_DAYS = 366;

function dayParam(ctx: RouteContext, name: string, fallback: string): string {
  const raw = ctx.query.get(name);
  if (!raw) return fallback;
  try {
    parseIsoDay(raw);
  } catch {
    throw DomainError.invalid(`${name} must be a date (YYYY-MM-DD)`);
  }
  return raw;
}

export function registerAnalyticsRoutes(router: Router, p: Platform, store: EventStore): void {
  const ids = new IdSequence("evt");

  router.post("/api/analytics/events", async (ctx) => {
    const result = ingestBatch(store, await readJson(ctx), {
      now: p.clock.now(),
      newId: () => ids.take(),
      customerId: ctx.principal?.customerId,
    });
    return json(result, 202);
  });

  router.get("/api/admin/analytics/summary", (ctx) => {
    requireRole(ctx, "staff");
    const today = isoDay(p.clock.now());
    const to = dayParam(ctx, "to", today);
    const from = dayParam(ctx, "from", isoDay(addDays(parseIsoDay(to), -29)));
    const span = daysBetween(parseIsoDay(from), parseIsoDay(to));
    if (span < 0) throw DomainError.invalid("from must not be after to");
    if (span >= MAX_SUMMARY_DAYS) throw DomainError.invalid(`range must not exceed ${MAX_SUMMARY_DAYS} days`);
    return json(summarize(store, p.deps.catalog, from, to));
  });

  router.get("/api/admin/analytics/cohorts", (ctx) => {
    requireRole(ctx, "staff");
    const weeks = Number(ctx.query.get("weeks") ?? "8");
    if (!Number.isInteger(weeks) || weeks < 1 || weeks > 52) throw DomainError.invalid("weeks must be an integer between 1 and 52");
    return json({ cohorts: weeklyCohorts(store.query({ type: "purchase" }), weeks, p.clock.now()) });
  });
}
