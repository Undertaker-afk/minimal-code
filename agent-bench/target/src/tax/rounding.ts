import type { Cents } from "../money";

/**
 * Splits `total` cents proportionally to `weights` with the largest-remainder method:
 * every share is floored, then the leftover cents go to the largest fractional parts
 * (ties to the earlier index). The shares always sum to exactly `total`.
 */
export function allocate(total: Cents, weights: readonly number[]): Cents[] {
  if (!Number.isInteger(total) || total < 0) throw new Error("total must be a non-negative integer");
  const weightSum = weights.reduce((a, b) => a + b, 0);
  if (weights.length === 0) return [];
  if (weightSum <= 0) {
    if (total === 0) return weights.map(() => 0);
    throw new Error("cannot allocate over zero weights");
  }
  const exact = weights.map((w) => (total * w) / weightSum);
  const shares = exact.map(Math.floor);
  let left = total - shares.reduce((a, b) => a + b, 0);
  const order = exact.map((x, i) => ({ i, frac: x - Math.floor(x) })).sort((a, b) => b.frac - a.frac || a.i - b.i);
  for (const { i } of order) {
    if (left === 0) break;
    shares[i]++;
    left--;
  }
  return shares;
}

/** VAT contained in a VAT-inclusive amount, rounded half up to the cent. */
export function vatFromGross(gross: Cents, ratePercent: number): Cents {
  return Math.round((gross * ratePercent) / (100 + ratePercent));
}
