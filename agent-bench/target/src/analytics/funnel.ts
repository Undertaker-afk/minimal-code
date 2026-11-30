import type { Session } from "./sessions";
import type { EventType } from "./types";

export const DEFAULT_FUNNEL: EventType[] = ["page_view", "product_view", "add_to_cart", "checkout_start", "purchase"];

export interface FunnelStep {
  step: EventType;
  sessions: number;
  /** Share of sessions that reached the first step. */
  rate: number;
}

/** Index of the last step a session completed in order, within `windowMs` of the first step. */
function reachedStep(session: Session, steps: readonly EventType[], windowMs: number): number {
  let reached = -1;
  let startedAt = 0;
  for (const e of session.events) {
    const next = steps[reached + 1];
    if (next === undefined) break;
    if (e.type !== next) continue;
    const t = Date.parse(e.at);
    if (reached === -1) startedAt = t;
    else if (t - startedAt > windowMs) break;
    reached++;
  }
  return reached;
}

export function funnel(sessions: readonly Session[], steps: readonly EventType[] = DEFAULT_FUNNEL, windowMs = 24 * 3_600_000): FunnelStep[] {
  const counts = steps.map(() => 0);
  for (const s of sessions) {
    const reached = reachedStep(s, steps, windowMs);
    for (let i = 0; i <= reached; i++) counts[i]++;
  }
  const base = counts[0] ?? 0;
  return steps.map((step, i) => ({ step, sessions: counts[i], rate: base ? counts[i] / base : 0 }));
}
