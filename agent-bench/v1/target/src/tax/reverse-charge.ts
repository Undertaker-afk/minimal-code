import { isEuCountry } from "./rates";

/** National VAT number formats after the 2-letter prefix (Greece uses "EL"). */
const FORMATS: Record<string, RegExp> = {
  AT: /^U\d{8}$/, BE: /^[01]\d{9}$/, BG: /^\d{9,10}$/, CY: /^\d{8}[A-Z]$/, CZ: /^\d{8,10}$/,
  DE: /^\d{9}$/, DK: /^\d{8}$/, EE: /^\d{9}$/, EL: /^\d{9}$/, ES: /^[A-Z0-9]\d{7}[A-Z0-9]$/,
  FI: /^\d{8}$/, FR: /^[A-Z0-9]{2}\d{9}$/, HR: /^\d{11}$/, HU: /^\d{8}$/, IE: /^\d{7}[A-Z]{1,2}$|^\d[A-Z+*]\d{5}[A-Z]$/,
  IT: /^\d{11}$/, LT: /^\d{9}$|^\d{12}$/, LU: /^\d{8}$/, LV: /^\d{11}$/, MT: /^\d{8}$/,
  NL: /^\d{9}B\d{2}$/, PL: /^\d{10}$/, PT: /^\d{9}$/, RO: /^\d{2,10}$/, SE: /^\d{12}$/, SI: /^\d{8}$/, SK: /^\d{10}$/,
};

export interface VatId {
  country: string;
  number: string;
}

/** Parses "DE 123 456 789" style ids; returns undefined when the format does not match. */
export function parseVatId(raw: string): VatId | undefined {
  const compact = raw.replace(/[\s.-]/g, "").toUpperCase();
  const prefix = compact.slice(0, 2);
  const number = compact.slice(2);
  const format = FORMATS[prefix];
  if (!format || !format.test(number)) return undefined;
  return { country: prefix === "EL" ? "GR" : prefix, number };
}

/**
 * Intra-community B2B supply: the buyer has a valid VAT id of the destination country and that
 * country is another EU member state. The buyer then accounts for VAT (reverse charge).
 */
export function isReverseCharge(vatId: string | undefined, country: string, homeCountry: string): boolean {
  if (!vatId) return false;
  const id = parseVatId(vatId);
  const dest = country.toUpperCase();
  return !!id && id.country === dest && dest !== homeCountry.toUpperCase() && isEuCountry(dest);
}
