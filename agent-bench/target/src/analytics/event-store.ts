import type { AnalyticsEvent, EventType } from "./types";

export interface EventQuery {
  type?: EventType | readonly EventType[];
  /** Inclusive lower bound. */
  from?: Date;
  /** Exclusive upper bound. */
  to?: Date;
  sessionId?: string;
  customerId?: string;
}

/**
 * Append-only, in-memory event log, deduplicated by `eventId`. The only mutation
 * besides `append` is GDPR erasure, which strips personal identifiers.
 */
export class EventStore {
  private events: AnalyticsEvent[] = [];
  private ids = new Set<string>();

  /** Returns false when an event with the same id was already stored. */
  append(event: AnalyticsEvent): boolean {
    if (this.ids.has(event.eventId)) return false;
    this.ids.add(event.eventId);
    this.events.push(Object.freeze({ ...event }));
    return true;
  }

  has(eventId: string): boolean {
    return this.ids.has(eventId);
  }

  query(q: EventQuery = {}): AnalyticsEvent[] {
    const types = q.type === undefined ? undefined : new Set<EventType>(typeof q.type === "string" ? [q.type] : q.type);
    const from = q.from?.getTime() ?? -Infinity;
    const to = q.to?.getTime() ?? Infinity;
    return this.events
      .filter((e) => {
        if (types && !types.has(e.type)) return false;
        if (q.sessionId !== undefined && e.sessionId !== q.sessionId) return false;
        if (q.customerId !== undefined && e.customerId !== q.customerId) return false;
        const t = Date.parse(e.at);
        return t >= from && t < to;
      })
      .sort((a, b) => a.at.localeCompare(b.at));
  }

  /** Removes the customer id and email from every event of that customer; returns how many changed. */
  eraseCustomer(customerId: string, email?: string): number {
    let changed = 0;
    this.events = this.events.map((e) => {
      if (e.customerId !== customerId && (email === undefined || e.email !== email)) return e;
      changed++;
      const { customerId: _c, email: _e, ...rest } = e;
      return Object.freeze(rest);
    });
    return changed;
  }

  get size(): number {
    return this.events.length;
  }
}
