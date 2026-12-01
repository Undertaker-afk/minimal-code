export interface BackoffPolicy {
  baseMs: number;
  factor: number;
  maxMs: number;
  /** 0..1, fraction of the delay that is randomized. */
  jitter: number;
}

export const defaultBackoff: BackoffPolicy = { baseMs: 1_000, factor: 2, maxMs: 5 * 60_000, jitter: 0 };

/** Delay before attempt number `attempt` (1-based retry count). */
export function backoffDelay(attempt: number, p: BackoffPolicy = defaultBackoff, random: () => number = Math.random): number {
  const raw = Math.min(p.maxMs, p.baseMs * p.factor ** Math.max(0, attempt - 1));
  if (p.jitter <= 0) return raw;
  const spread = raw * p.jitter;
  return Math.round(raw - spread + random() * spread * 2);
}

export interface RetryOptions {
  attempts: number;
  policy?: BackoffPolicy;
  sleep?: (ms: number) => Promise<void>;
  retryIf?: (error: unknown) => boolean;
}

/** Calls `fn` until it succeeds or `attempts` are used up; rethrows the last error. */
export async function retry<T>(fn: (attempt: number) => Promise<T>, opts: RetryOptions): Promise<T> {
  const sleep = opts.sleep ?? ((ms) => new Promise((r) => setTimeout(r, ms)));
  let last: unknown;
  for (let attempt = 1; attempt <= opts.attempts; attempt++) {
    try {
      return await fn(attempt);
    } catch (e) {
      last = e;
      if (attempt === opts.attempts || (opts.retryIf && !opts.retryIf(e))) break;
      await sleep(backoffDelay(attempt, opts.policy));
    }
  }
  throw last;
}
