/**
 * Map whose entries expire after a fixed time. No capacity limit and no LRU order;
 * expired entries are removed lazily on access or by `sweep()`.
 */
export class TtlMap<K, V> {
  private entries = new Map<K, { value: V; expiresAt: number }>();

  constructor(private readonly ttlMs: number, private readonly now: () => number = Date.now) {}

  set(key: K, value: V, ttlMs = this.ttlMs): void {
    this.entries.set(key, { value, expiresAt: this.now() + ttlMs });
  }

  get(key: K): V | undefined {
    const e = this.entries.get(key);
    if (!e) return undefined;
    if (this.now() >= e.expiresAt) {
      this.entries.delete(key);
      return undefined;
    }
    return e.value;
  }

  delete(key: K): boolean {
    return this.entries.delete(key);
  }

  /** Removes expired entries, returns how many were removed. */
  sweep(): number {
    const t = this.now();
    let removed = 0;
    for (const [k, e] of this.entries) {
      if (t >= e.expiresAt) {
        this.entries.delete(k);
        removed++;
      }
    }
    return removed;
  }

  get size(): number {
    this.sweep();
    return this.entries.size;
  }
}
