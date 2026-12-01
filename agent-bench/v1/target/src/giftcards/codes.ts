import { DomainError } from "../util/result";

const ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const GROUP_SIZE = 4;
const GROUPS = 4;
const BODY_LENGTH = GROUP_SIZE * GROUPS;

/** Generates a random code body whose final symbol is a Luhn-mod-N checksum. */
export function randomCodeBody(random: () => number = Math.random): string {
  let payload = "";
  for (let i = 0; i < BODY_LENGTH - 1; i++) {
    payload += ALPHABET[Math.floor(random() * ALPHABET.length)]!;
  }
  return payload + checksumChar(payload);
}

export function formatGiftCardCode(body: string): string {
  const normalized = normalizeRawCode(body);
  const groups: string[] = [];
  for (let i = 0; i < normalized.length; i += GROUP_SIZE) {
    groups.push(normalized.slice(i, i + GROUP_SIZE));
  }
  return groups.join("-");
}

export function normalizeRawCode(input: string): string {
  const clean = input.toUpperCase().replace(/[\s-]/g, "");
  if (clean.length !== BODY_LENGTH) {
    throw DomainError.invalid(`gift card code must contain ${BODY_LENGTH} characters`, [
      { path: "code", message: `expected ${BODY_LENGTH} alphanumeric characters` },
    ]);
  }
  for (let i = 0; i < clean.length; i++) {
    const ch = clean[i]!;
    if (ALPHABET.indexOf(ch) < 0) {
      throw DomainError.invalid("gift card code contains invalid characters", [
        { path: "code", message: `character '${ch}' is not permitted` },
      ]);
    }
  }
  return clean;
}

/**
 * Luhn-mod-N checksum over a 32-symbol alphabet. The check symbol makes the whole
 * body satisfy the checksum, catching most single-character and transposition errors.
 */
export function checksumChar(payload: string): string {
  const n = ALPHABET.length;
  let factor = 2;
  let sum = 0;
  for (let i = payload.length - 1; i >= 0; i--) {
    const codePoint = ALPHABET.indexOf(payload[i]!);
    if (codePoint < 0) throw new Error(`invalid code point: ${payload[i]}`);
    let addend = factor * codePoint;
    factor = factor === 2 ? 1 : 2;
    addend = Math.floor(addend / n) + (addend % n);
    sum += addend;
  }
  const checkCodePoint = (n - (sum % n)) % n;
  return ALPHABET[checkCodePoint]!;
}

export function hasValidChecksum(input: string): boolean {
  const clean = normalizeRawCode(input);
  return checksumChar(clean.slice(0, -1)) === clean[clean.length - 1];
}

export function parseGiftCardCode(input: string): string {
  const clean = normalizeRawCode(input);
  if (!hasValidChecksum(clean)) {
    throw DomainError.invalid("gift card code checksum is invalid", [
      { path: "code", message: "checksum verification failed" },
    ]);
  }
  return formatGiftCardCode(clean);
}

export function isGiftCardCode(input: string): boolean {
  try {
    parseGiftCardCode(input);
    return true;
  } catch {
    return false;
  }
}

export function maskGiftCardCode(formattedCode: string): string {
  const clean = normalizeRawCode(formattedCode);
  return `****-****-****-${clean.slice(-4)}`;
}
