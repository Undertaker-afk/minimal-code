import type { KeyValueStorage } from "../core/storage";

export type TrackedType = "page_view" | "product_view" | "search" | "add_to_cart" | "checkout_start";

export interface TrackedEvent {
  eventId: string;
  type: TrackedType;
  sessionId: string;
  at: string;
  sku?: string;
  query?: string;
  path?: string;
}

export interface TrackerOptions {
  storage: KeyValueStorage;
  send: (events: TrackedEvent[]) => Promise<unknown>;
  now?: () => Date;
  newId?: () => string;
  /** Schedules a deferred flush; returns a cancel function. */
  schedule?: (fn: () => void, ms: number) => () => void;
  batchSize?: number;
  flushAfterMs?: number;
}

const SESSION_KEY = "shopkeep.analytics.session";
const MAX_BATCH = 50;

/** Batches events and posts them to `/api/analytics/events`. Analytics must never break the shop. */
export class Tracker {
  private queue: TrackedEvent[] = [];
  private cancelTimer?: () => void;
  readonly sessionId: string;

  constructor(private readonly opts: TrackerOptions) {
    const id = opts.newId ?? (() => crypto.randomUUID());
    let sid = opts.storage.getItem(SESSION_KEY);
    if (!sid) {
      sid = id();
      opts.storage.setItem(SESSION_KEY, sid);
    }
    this.sessionId = sid;
  }

  track(type: TrackedType, data: { sku?: string; query?: string; path?: string } = {}): void {
    const now = this.opts.now?.() ?? new Date();
    const newId = this.opts.newId ?? (() => crypto.randomUUID());
    this.queue.push({ eventId: newId(), type, sessionId: this.sessionId, at: now.toISOString(), ...data });
    if (this.queue.length >= (this.opts.batchSize ?? 10)) void this.flush();
    else if (!this.cancelTimer) {
      const schedule = this.opts.schedule ?? ((fn, ms) => {
        const t = setTimeout(fn, ms);
        return () => clearTimeout(t);
      });
      this.cancelTimer = schedule(() => void this.flush(), this.opts.flushAfterMs ?? 3000);
    }
  }

  async flush(): Promise<void> {
    this.cancelTimer?.();
    this.cancelTimer = undefined;
    while (this.queue.length) {
      const batch = this.queue.splice(0, MAX_BATCH);
      try {
        await this.opts.send(batch);
      } catch {
        return; // dropped: losing a few events beats retry storms against a failing endpoint
      }
    }
  }

  pending(): number {
    return this.queue.length;
  }
}

/** Browser transport: fetch normally, sendBeacon when the page is going away. */
export function beaconSender(url = "/api/analytics/events"): (events: TrackedEvent[]) => Promise<unknown> {
  return async (events) => {
    const body = JSON.stringify({ events });
    if (document.visibilityState === "hidden" && navigator.sendBeacon) {
      navigator.sendBeacon(url, new Blob([body], { type: "application/json" }));
      return;
    }
    await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body, keepalive: true });
  };
}
