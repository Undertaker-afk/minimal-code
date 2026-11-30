import { DomainError } from "../util/result";

interface PostalRule {
  pattern: RegExp;
  /** Canonical formatting applied after a successful match. */
  format?: (match: RegExpMatchArray) => string;
  example: string;
}

/** Postal code formats for the countries the shop ships to most; other countries get a loose check. */
const RULES: Record<string, PostalRule> = {
  DE: { pattern: /^(\d{5})$/, example: "10115" },
  AT: { pattern: /^([1-9]\d{3})$/, example: "1010" },
  FR: { pattern: /^(\d{5})$/, example: "75001" },
  IT: { pattern: /^(\d{5})$/, example: "00184" },
  ES: { pattern: /^((?:0[1-9]|[1-4]\d|5[0-2])\d{3})$/, example: "28013" },
  BE: { pattern: /^([1-9]\d{3})$/, example: "1000" },
  NL: { pattern: /^([1-9]\d{3}) ?((?!SA|SD|SS)[A-Z]{2})$/, format: (m) => `${m[1]} ${m[2]}`, example: "1012 AB" },
  PL: { pattern: /^(\d{2})-?(\d{3})$/, format: (m) => `${m[1]}-${m[2]}`, example: "00-950" },
  SE: { pattern: /^([1-9]\d{2}) ?(\d{2})$/, format: (m) => `${m[1]} ${m[2]}`, example: "114 55" },
  IE: { pattern: /^([AC-FHKNPRTV-Y]\d{2}|D6W) ?([0-9AC-FHKNPRTV-Y]{4})$/, format: (m) => `${m[1]} ${m[2]}`, example: "D02 X285" },
};

const LOOSE = /^[A-Z0-9][A-Z0-9 -]{1,9}$/;

export function hasPostalRule(country: string): boolean {
  return country in RULES;
}

/** Returns the canonical postal code for `country` or throws a DomainError naming the field. */
export function normalizePostalCode(country: string, raw: string): string {
  const code = raw.trim().toUpperCase().replace(/\s+/g, " ");
  const rule = RULES[country];
  if (!rule) {
    if (LOOSE.test(code)) return code;
    throw postalError(`postal code "${raw}" is not valid`);
  }
  const m = code.match(rule.pattern);
  if (!m) throw postalError(`postal code "${raw}" is not valid for ${country} (e.g. ${rule.example})`);
  return rule.format ? rule.format(m) : m[1];
}

function postalError(message: string): DomainError {
  return DomainError.invalid(message, [{ path: "postalCode", message: "is not valid for the country" }]);
}
