import { DomainError } from "../util/result";

interface PostalRule {
  pattern: RegExp;
  format?: (m: RegExpMatchArray) => string;
  example: string;
}

const RULES: Record<string, PostalRule> = {
  DE: { pattern: /^(\d{5})$/, example: "10115" },
  AT: { pattern: /^(\d{4})$/, example: "1010" },
  CH: { pattern: /^(\d{4})$/, example: "8001" },
  FR: { pattern: /^(\d{5})$/, example: "75001" },
  NL: { pattern: /^(\d{4}) ?([A-Z]{2})$/i, format: (m) => `${m[1]} ${m[2].toUpperCase()}`, example: "1012 AB" },
  GB: { pattern: /^([A-Z]{1,2}\d[A-Z\d]?) ?(\d[A-Z]{2})$/i, format: (m) => `${m[1].toUpperCase()} ${m[2].toUpperCase()}`, example: "SW1A 1AA" },
  SE: { pattern: /^(\d{3}) ?(\d{2})$/, format: (m) => `${m[1]} ${m[2]}`, example: "114 55" },
  PL: { pattern: /^(\d{2})-?(\d{3})$/, format: (m) => `${m[1]}-${m[2]}`, example: "00-001" },
  IE: { pattern: /^([AC-FHKNPRTV-Y]\d{2}) ?([0-9AC-FHKNPRTV-Y]{4})$/i, format: (m) => `${m[1].toUpperCase()} ${m[2].toUpperCase()}`, example: "D02 X285" },
  IT: { pattern: /^(\d{5})$/, example: "00100" },
  ES: { pattern: /^(\d{5})$/, example: "28001" },
  PT: { pattern: /^(\d{4})-?(\d{3})$/, format: (m) => `${m[1]}-${m[2]}`, example: "1000-001" },
  NO: { pattern: /^(\d{4})$/, example: "0150" },
  DK: { pattern: /^(\d{4})$/, example: "1050" },
  FI: { pattern: /^(\d{5})$/, example: "00100" },
  BE: { pattern: /^(\d{4})$/, example: "1000" },
  CZ: { pattern: /^(\d{3}) ?(\d{2})$/, format: (m) => `${m[1]} ${m[2]}`, example: "110 00" },
  HU: { pattern: /^(\d{4})$/, example: "1011" },
  RO: { pattern: /^(\d{6})$/, example: "010011" },
  BG: { pattern: /^(\d{4})$/, example: "1000" },
  HR: { pattern: /^(\d{5})$/, example: "10000" },
  SI: { pattern: /^(\d{4})$/, example: "1000" },
  SK: { pattern: /^(\d{3}) ?(\d{2})$/, format: (m) => `${m[1]} ${m[2]}`, example: "811 01" },
  EE: { pattern: /^(\d{5})$/, example: "10111" },
  LV: { pattern: /^LV-?(\d{4})$/i, format: (m) => `LV-${m[1]}`, example: "LV-1050" },
  LT: { pattern: /^LT-?(\d{5})$/i, format: (m) => `LT-${m[1]}`, example: "LT-01001" },
  LU: { pattern: /^(\d{4})$/, example: "1009" },
  MT: { pattern: /^([A-Z]{3}) ?(\d{4})$/i, format: (m) => `${m[1].toUpperCase()} ${m[2]}`, example: "VLT 1117" },
  CY: { pattern: /^(\d{4})$/, example: "1010" },
  GR: { pattern: /^(\d{3}) ?(\d{2})$/, format: (m) => `${m[1]} ${m[2]}`, example: "104 31" },
};

export function hasPostalRule(country: string): boolean {
  return country.toUpperCase() in RULES;
}

export function normalizePostalCode(country: string, raw: string): string {
  const code = country.toUpperCase();
  const value = raw.trim();
  if (!value) throw DomainError.invalid("postal code is required", [{ path: "postalCode", message: "is required" }]);
  const rule = RULES[code];
  if (!rule) return value.toUpperCase().replace(/\s+/g, " ");
  const m = value.match(rule.pattern);
  if (!m) throw DomainError.invalid(`invalid postal code for ${code} (e.g. ${rule.example})`, [{ path: "postalCode", message: `invalid for ${code}` }]);
  return rule.format ? rule.format(m) : m[1];
}