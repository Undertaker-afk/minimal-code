/**
 * Splits an integer amount proportionally to weights so the parts sum exactly to the
 * amount (largest-remainder method). Zero total weight splits evenly.
 */
export function allocate(amount: number, weights: readonly number[]): number[] {
  if (weights.length === 0) return [];
  const total = weights.reduce((a, w) => a + w, 0);
  const shares = weights.map((w) => (total > 0 ? (amount * w) / total : amount / weights.length));
  const parts = shares.map(Math.floor);
  let rest = amount - parts.reduce((a, b) => a + b, 0);
  const order = shares.map((s, i) => ({ i, frac: s - Math.floor(s) })).sort((a, b) => b.frac - a.frac || a.i - b.i);
  for (let k = 0; rest > 0; k = (k + 1) % order.length, rest--) parts[order[k].i]++;
  return parts;
}
