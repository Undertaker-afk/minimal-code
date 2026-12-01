/**
 * Typed in-process publish/subscribe. Domains publish facts ("order.placed"),
 * other domains (notifications, analytics, audit log) subscribe.
 */
export type Handler<T> = (payload: T) => void | Promise<void>;

export class EventBus<Events extends Record<string, unknown>> {
  private handlers = new Map<keyof Events, Set<Handler<never>>>();
  private pending = new Set<Promise<void>>();

  constructor(private readonly onError: (event: string, error: unknown) => void = (e, x) => console.error(`event ${e} handler failed`, x)) {}

  on<K extends keyof Events>(event: K, handler: Handler<Events[K]>): () => void {
    let set = this.handlers.get(event);
    if (!set) this.handlers.set(event, (set = new Set()));
    set.add(handler as Handler<never>);
    return () => set.delete(handler as Handler<never>);
  }

  /** Calls every handler; async handlers run in the background (see `drain`). Errors never reach the publisher. */
  emit<K extends keyof Events>(event: K, payload: Events[K]): void {
    for (const h of this.handlers.get(event) ?? []) {
      try {
        const r = (h as Handler<Events[K]>)(payload);
        if (r instanceof Promise) {
          const p = r.catch((e) => this.onError(String(event), e)).finally(() => this.pending.delete(p));
          this.pending.add(p);
        }
      } catch (e) {
        this.onError(String(event), e);
      }
    }
  }

  /** Waits until all async handlers started so far have settled. */
  async drain(): Promise<void> {
    while (this.pending.size) await Promise.all([...this.pending]);
  }

  listenerCount(event: keyof Events): number {
    return this.handlers.get(event)?.size ?? 0;
  }
}
