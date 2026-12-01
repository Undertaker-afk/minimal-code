const priceFormats = new Map<string, Intl.NumberFormat>();

export function formatPrice(cents: number, locale = "en-IE", currency = "EUR"): string {
  const key = `${locale}|${currency}`;
  let fmt = priceFormats.get(key);
  if (!fmt) {
    fmt = new Intl.NumberFormat(locale, { style: "currency", currency });
    priceFormats.set(key, fmt);
  }
  return fmt.format(cents / 100);
}

export function formatDate(iso: string, locale = "en-IE"): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleDateString(locale, { day: "numeric", month: "short", year: "numeric" });
}

export function formatDateTime(iso: string, locale = "en-IE"): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(locale, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

export function formatPercent(ratio: number, locale = "en-IE"): string {
  return new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 1 }).format(ratio);
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** "pending_payment" -> "Pending payment" */
export function humanize(value: string): string {
  const s = value.replace(/[_-]+/g, " ").trim();
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** Parses a euro amount typed by a person ("12,50", "12.5") into cents. */
export function parseEuros(input: string): number | undefined {
  const s = input.trim().replace(",", ".");
  if (!s) return undefined;
  const n = Number(s);
  return Number.isFinite(n) && n >= 0 ? Math.round(n * 100) : undefined;
}
