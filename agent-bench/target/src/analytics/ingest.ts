import { DomainError, ok, type FieldIssue } from "../util/result";
import { array, literal, object, optional, refine, string } from "../util/schema";
import type { EventStore } from "./event-store";
import { CLIENT_EVENT_TYPES, type AnalyticsEvent } from "./types";

export const MAX_BATCH = 50;

const isoTimestamp = refine(string({ max: 40 }), (v) => (Number.isNaN(Date.parse(v)) ? "must be an ISO timestamp" : undefined));

const clientEvent = object({
  eventId: optional(string({ min: 1, max: 64 })),
  type: literal(...CLIENT_EVENT_TYPES),
  sessionId: string({ min: 1, max: 64 }),
  sku: optional(string({ min: 1, max: 64 })),
  query: optional(string({ max: 200 })),
  path: optional(string({ max: 500 })),
  at: optional(isoTimestamp),
});

/** Items are validated one by one in `ingestBatch`, so the batch schema only checks the envelope. */
const batch = object({ events: array({ parse: (v: unknown) => ok(v) }, { min: 1, max: MAX_BATCH }) });

export interface IngestContext {
  now: Date;
  newId: () => string;
  /** Set when the caller is signed in, so purchases can be attributed to the session. */
  customerId?: string;
}

export interface IngestResult {
  accepted: number;
  rejected: number;
  duplicates: number;
  issues: FieldIssue[];
}

/** Clients' clocks drift: timestamps in the future are clamped to the ingestion time. */
export function clampTimestamp(at: string | undefined, now: Date): string {
  if (at === undefined) return now.toISOString();
  const t = Date.parse(at);
  return new Date(Math.min(t, now.getTime())).toISOString();
}

/** Validates each event independently; one bad event does not reject the batch. */
export function ingestBatch(store: EventStore, body: unknown, ctx: IngestContext): IngestResult {
  const outer = batch.parse(body);
  if (!outer.ok) throw DomainError.invalid(`invalid batch: ${outer.error.map((i) => `${i.path} ${i.message}`).join("; ")}`, outer.error);
  const result: IngestResult = { accepted: 0, rejected: 0, duplicates: 0, issues: [] };
  outer.value.events.forEach((raw, i) => {
    const parsed = clientEvent.parse(raw, `events[${i}]`);
    if (!parsed.ok) {
      result.rejected++;
      result.issues.push(...parsed.error);
      return;
    }
    const { at, eventId, ...fields } = parsed.value;
    const event: AnalyticsEvent = { ...fields, eventId: eventId ?? ctx.newId(), at: clampTimestamp(at, ctx.now) };
    if (ctx.customerId) event.customerId = ctx.customerId;
    if (store.append(event)) result.accepted++;
    else result.duplicates++;
  });
  return result;
}
