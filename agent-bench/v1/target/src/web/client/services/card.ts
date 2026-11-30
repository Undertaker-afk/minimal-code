/** Client-side card checks so obvious typos fail before a round trip. The server stays authoritative. */

export function digits(input: string): string {
  return input.replace(/\D/g, "");
}

export function luhnValid(number: string): boolean {
  const d = digits(number);
  if (d.length < 12 || d.length > 19) return false;
  let sum = 0;
  for (let i = 0; i < d.length; i++) {
    let n = Number(d[d.length - 1 - i]);
    if (i % 2 === 1) {
      n *= 2;
      if (n > 9) n -= 9;
    }
    sum += n;
  }
  return sum % 10 === 0;
}

/** "4242424242424242" -> "4242 4242 4242 4242" (for display while typing). */
export function groupCardNumber(input: string): string {
  return digits(input).slice(0, 19).replace(/(\d{4})(?=\d)/g, "$1 ");
}

/** Accepts "MM/YY" or "MM/YYYY"; returns undefined when malformed or in the past. */
export function parseExpiry(input: string, now = new Date()): { expMonth: number; expYear: number } | undefined {
  const m = /^\s*(\d{1,2})\s*\/\s*(\d{2}|\d{4})\s*$/.exec(input);
  if (!m) return undefined;
  const expMonth = Number(m[1]);
  const expYear = m[2].length === 2 ? 2000 + Number(m[2]) : Number(m[2]);
  if (expMonth < 1 || expMonth > 12) return undefined;
  const endOfMonth = new Date(Date.UTC(expYear, expMonth, 1));
  return endOfMonth > now ? { expMonth, expYear } : undefined;
}
