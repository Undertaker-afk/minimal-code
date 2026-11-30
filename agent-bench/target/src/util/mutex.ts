/**
 * Promise-based mutex. `run` executes critical sections one at a time in call order.
 * A rejected section releases the lock for the next caller.
 */
export class Mutex {
  private tail: Promise<unknown> = Promise.resolve();
  private waiting = 0;

  run<T>(fn: () => Promise<T> | T): Promise<T> {
    this.waiting++;
    const result = this.tail.then(fn);
    this.tail = result.then(
      () => this.waiting--,
      () => this.waiting--,
    );
    return result;
  }

  get pending(): number {
    return this.waiting;
  }
}

/** One mutex per key, created on demand and dropped when idle. */
export class KeyedMutex<K> {
  private locks = new Map<K, Mutex>();

  async run<T>(key: K, fn: () => Promise<T> | T): Promise<T> {
    let m = this.locks.get(key);
    if (!m) this.locks.set(key, (m = new Mutex()));
    try {
      return await m.run(fn);
    } finally {
      if (m.pending === 0) this.locks.delete(key);
    }
  }

  get size(): number {
    return this.locks.size;
  }
}
