export function groupBy<T, K>(items: Iterable<T>, key: (item: T) => K): Map<K, T[]> {
  const out = new Map<K, T[]>();
  for (const item of items) {
    const k = key(item);
    const list = out.get(k);
    if (list) list.push(item);
    else out.set(k, [item]);
  }
  return out;
}

export function sumBy<T>(items: Iterable<T>, value: (item: T) => number): number {
  let total = 0;
  for (const item of items) total += value(item);
  return total;
}

/** Stable sort by one or more keys; prefix a key with "-" in `compareBy` to sort descending. */
export function sortBy<T>(items: readonly T[], ...keys: ((item: T) => number | string)[]): T[] {
  return [...items].sort((a, b) => {
    for (const k of keys) {
      const x = k(a), y = k(b);
      if (x < y) return -1;
      if (x > y) return 1;
    }
    return 0;
  });
}

export function topN<T>(items: readonly T[], n: number, score: (item: T) => number): T[] {
  return [...items].sort((a, b) => score(b) - score(a)).slice(0, n);
}

export function uniq<T>(items: Iterable<T>): T[] {
  return [...new Set(items)];
}
