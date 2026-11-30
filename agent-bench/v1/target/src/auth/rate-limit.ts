import type { Clock } from "../util/clock";

export interface LimitDecision {
  allowed: boolean;
  /** Milliseconds until the oldest counted event leaves the window (0 when allowed). */
  retryAfterMs: number;
}

/**
 * Sliding-window counter: at most `limit` events per key within any `windowMs` span.
 * Used for failed logins, keyed by email + client ip.
 */
export class SlidingWindowLimiter {
  private hits = new Map<string, number[]>();

  constructor(private readonly clock: Clock, private readonly limit: number, private readonly windowMs: number) {}

  check(key: string): LimitDecision {
    const events = this.prune(key);
    if (events.length < this.limit) return { allowed: true, retryAfterMs: 0 };
    return { allowed: false, retryAfterMs: events[0] + this.windowMs - this.clock.now().getTime() };
  }

  record(key: string): void {
    const events = this.prune(key);
    events.push(this.clock.now().getTime());
    this.hits.set(key, events);
  }

  reset(key: string): void {
    this.hits.delete(key);
  }

  private prune(key: string): number[] {
    const cutoff = this.clock.now().getTime() - this.windowMs;
    const events = (this.hits.get(key) ?? []).filter((t) => t > cutoff);
    if (events.length) this.hits.set(key, events);
    else this.hits.delete(key);
    return events;
  }
}
