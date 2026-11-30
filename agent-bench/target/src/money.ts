/** Money is always an integer number of cents. */
export type Cents = number;

export function toCents(euros: number): Cents {
  return Math.round(euros * 100);
}

export function assertCents(value: number, what = "amount"): Cents {
  if (!Number.isInteger(value)) throw new Error(`${what} must be an integer number of cents`);
  return value;
}

/**
 * Format cents as a EUR string, e.g. 123456 -> "€1,234.56".
 */
export function formatMoney(cents: Cents): string {
  const euros = Math.floor(cents / 100);
  const rest = cents % 100;
  const grouped = String(euros).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `€${grouped}.${String(rest).padStart(2, "0")}`;
}

/** Percentage of an amount, rounded half up to the nearest cent. */
export function percentOf(cents: Cents, percent: number): Cents {
  return Math.round((cents * percent) / 100);
}

export function sum(values: Cents[]): Cents {
  return values.reduce((a, b) => a + b, 0);
}
