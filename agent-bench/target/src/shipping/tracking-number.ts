import type { CarrierId } from "./carriers";

/**
 * Carrier-style tracking numbers. Each carrier has its own shape and check digit, so a
 * mistyped number is rejected before it reaches the carrier's API:
 * - DHL: 12 digits, DPD: 14 digits, GLS: 11 digits — last digit is a mod-10 check (weights 3,1 from the right)
 * - UPS: `1Z` + 6-char shipper + 2-digit service + 7 digits + UPS check digit
 */
interface Format {
  carrier: CarrierId;
  pattern: RegExp;
  body(random: () => number): string;
  check(body: string): number;
}

const digits = (n: number, random: () => number) => Array.from({ length: n }, () => Math.floor(random() * 10)).join("");

/** Mod-10 with alternating weights 3 and 1, starting at the rightmost body digit. */
export function mod10Check(body: string): number {
  let sum = 0;
  for (let i = 0; i < body.length; i++) sum += Number(body[body.length - 1 - i]) * (i % 2 === 0 ? 3 : 1);
  return (10 - (sum % 10)) % 10;
}

/** UPS: letters map to digits ((code - 63) mod 10), even positions count double. */
export function upsCheck(body: string): number {
  let sum = 0;
  [...body.slice(2)].forEach((ch, i) => {
    const v = /\d/.test(ch) ? Number(ch) : (ch.charCodeAt(0) - 63) % 10;
    sum += i % 2 === 1 ? v * 2 : v;
  });
  return (10 - (sum % 10)) % 10;
}

const UPS_SHIPPER = "SK4E21";
const UPS_SERVICE = "01";

const FORMATS: readonly Format[] = [
  { carrier: "DHL", pattern: /^\d{12}$/, body: (r) => digits(11, r), check: mod10Check },
  { carrier: "DPD", pattern: /^\d{14}$/, body: (r) => digits(13, r), check: mod10Check },
  { carrier: "GLS", pattern: /^\d{11}$/, body: (r) => digits(10, r), check: mod10Check },
  { carrier: "UPS", pattern: /^1Z[0-9A-Z]{6}\d{2}\d{8}$/, body: (r) => `1Z${UPS_SHIPPER}${UPS_SERVICE}${digits(7, r)}`, check: upsCheck },
];

/** The carrier whose format and check digit the number satisfies, if any. */
export function carrierOfTrackingNumber(value: string): CarrierId | undefined {
  const n = value.replace(/\s+/g, "").toUpperCase();
  const f = FORMATS.find((x) => x.pattern.test(n));
  return f && f.check(n.slice(0, -1)) === Number(n.slice(-1)) ? f.carrier : undefined;
}

export function isValidTrackingNumber(value: string, carrier?: CarrierId): boolean {
  const found = carrierOfTrackingNumber(value);
  return found !== undefined && (carrier === undefined || found === carrier);
}

/** Issues unique tracking numbers; `random` is injectable for deterministic tests. */
export class TrackingNumberIssuer {
  private issued = new Set<string>();

  constructor(private readonly random: () => number = Math.random) {}

  issue(carrier: CarrierId): string {
    const f = FORMATS.find((x) => x.carrier === carrier)!;
    for (;;) {
      const body = f.body(this.random);
      const n = `${body}${f.check(body)}`;
      if (!this.issued.has(n)) {
        this.issued.add(n);
        return n;
      }
    }
  }
}
