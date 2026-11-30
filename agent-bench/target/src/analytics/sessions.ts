import { groupBy } from "../util/collections";
import { SESSION_GAP_MS, type AnalyticsEvent } from "./types";

export interface Session {
  /** Client session id, suffixed `#n` when the visit was split by inactivity. */
  id: string;
  start: Date;
  end: Date;
  customerId?: string;
  events: AnalyticsEvent[];
}

/** Splits each client session into visits whenever it is idle for longer than `gapMs`. */
export function buildSessions(events: readonly AnalyticsEvent[], gapMs = SESSION_GAP_MS): Session[] {
  const sessions: Session[] = [];
  for (const [sessionId, list] of groupBy(events, (e) => e.sessionId)) {
    const sorted = [...list].sort((a, b) => a.at.localeCompare(b.at));
    let current: Session | undefined;
    let n = 0;
    for (const e of sorted) {
      const t = new Date(e.at);
      if (!current || t.getTime() - current.end.getTime() > gapMs) {
        n++;
        current = { id: n === 1 ? sessionId : `${sessionId}#${n}`, start: t, end: t, events: [] };
        sessions.push(current);
      }
      current.end = t;
      current.events.push(e);
      current.customerId ??= e.customerId;
    }
  }
  return sessions.sort((a, b) => a.start.getTime() - b.start.getTime());
}

/** The client session a signed-in customer was active in shortly before `at`, if any. */
export function activeSessionId(events: readonly AnalyticsEvent[], customerId: string, at: Date, gapMs = SESSION_GAP_MS): string | undefined {
  let best: AnalyticsEvent | undefined;
  for (const e of events) {
    if (e.customerId !== customerId || e.type === "purchase") continue;
    const age = at.getTime() - Date.parse(e.at);
    if (age < 0 || age > gapMs) continue;
    if (!best || e.at > best.at) best = e;
  }
  return best?.sessionId;
}
