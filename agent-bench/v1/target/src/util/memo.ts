/**
 * Memoize a single-argument function by a derived key. Unbounded: use only for
 * small, finite key spaces (e.g. per-country tables, normalized tokens).
 */
export function memoize<A, R>(fn: (arg: A) => R, key: (arg: A) => unknown = (a) => a): ((arg: A) => R) & { clear(): void } {
  const cache = new Map<unknown, R>();
  const wrapped = (arg: A): R => {
    const k = key(arg);
    if (cache.has(k)) return cache.get(k)!;
    const v = fn(arg);
    cache.set(k, v);
    return v;
  };
  return Object.assign(wrapped, { clear: () => cache.clear() });
}
