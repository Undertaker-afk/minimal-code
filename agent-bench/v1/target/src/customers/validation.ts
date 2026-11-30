import { DomainError } from "../util/result";

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

/** Canonical form used for uniqueness checks: trimmed and lower-cased. */
export function normalizeEmail(raw: string): string {
  const email = raw.trim().toLowerCase();
  if (email.length > 254 || !EMAIL.test(email)) throw DomainError.invalid("email has an invalid format", [{ path: "email", message: "has an invalid format" }]);
  return email;
}

const CALLING_CODES: Record<string, string> = {
  DE: "49", AT: "43", FR: "33", NL: "31", IT: "39", ES: "34", BE: "32", PL: "48", SE: "46", IE: "353", CH: "41", DK: "45",
};

/**
 * Normalizes a phone number to E.164 (`+4930123456`). National numbers starting with a single 0
 * are interpreted in `homeCountry`; `00` is treated as the international prefix.
 */
export function normalizePhone(raw: string, homeCountry = "DE"): string {
  let digits = raw.trim().replace(/[\s\-().\/]/g, "");
  if (digits.startsWith("00")) digits = `+${digits.slice(2)}`;
  else if (digits.startsWith("0")) {
    const code = CALLING_CODES[homeCountry];
    if (!code) throw invalidPhone();
    digits = `+${code}${digits.slice(1)}`;
  }
  if (!/^\+[1-9]\d{6,14}$/.test(digits)) throw invalidPhone();
  return digits;
}

function invalidPhone(): DomainError {
  return DomainError.invalid("phone must be an international or national phone number", [{ path: "phone", message: "has an invalid format" }]);
}

/** Collapses inner whitespace and enforces a sensible length. */
export function normalizeName(raw: string, field = "name"): string {
  const name = raw.trim().replace(/\s+/g, " ");
  if (name.length < 1 || name.length > 120) throw DomainError.invalid(`${field} must have 1 to 120 characters`, [{ path: field, message: "must have 1 to 120 characters" }]);
  return name;
}
