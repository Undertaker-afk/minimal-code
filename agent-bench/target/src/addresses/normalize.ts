import { DomainError } from "../util/result";
import { countryByCode } from "./countries";
import { normalizePostalCode } from "./postal-codes";
import type { AddressInput, NormalizedAddress } from "./types";

const WS = /\s+/g;

function clean(s: string): string {
  return s.trim().replace(WS, " ");
}

function titleCaseCity(city: string): string {
  return clean(city)
    .split(" ")
    .filter(Boolean)
    .map((w) => w[0].toUpperCase() + w.slice(1).toLowerCase())
    .join(" ");
}

function normalizeLine(line: string): string {
  let out = clean(line);
  out = out.replace(/strasse\b/gi, "straße").replace(/\bstr\.\b/gi, "Straße");
  // capitalize Straße when it appears as part of a street name (keep German ß)
  out = out.replace(/straße/g, "Straße");
  return out;
}

export function normalizeAddress(input: AddressInput, now = new Date()): NormalizedAddress {
  const countryCode = clean(input.country).toUpperCase();
  if (!/^[A-Z]{2}$/.test(countryCode)) {
    throw DomainError.invalid("invalid country code", [{ path: "country", message: "must be ISO alpha-2" }]);
  }
  const country = countryByCode(countryCode);
  if (!country) {
    throw DomainError.invalid(`unsupported country: ${countryCode}`, [{ path: "country", message: "not a supported destination" }]);
  }

  const line1 = normalizeLine(input.line1);
  const line2 = input.line2 ? normalizeLine(input.line2) : undefined;
  const city = titleCaseCity(input.city);
  const postalCode = normalizePostalCode(countryCode, input.postalCode);

  const issues: { path: string; message: string }[] = [];
  if (!line1) issues.push({ path: "line1", message: "is required" });
  if (!city) issues.push({ path: "city", message: "is required" });
  if (issues.length) throw DomainError.invalid("invalid address", issues);

  const normalized: NormalizedAddress = {
    name: clean(input.name),
    line1,
    line2: line2 && line2.length > 0 ? line2 : undefined,
    city,
    postalCode,
    country: countryCode,
    isDefault: input.isDefault ?? false,
    fingerprint: "",
    normalizedAt: now.toISOString(),
  };
  normalized.fingerprint = addressFingerprint(normalized);
  return normalized;
}

export function addressFingerprint(a: Pick<NormalizedAddress, "line1" | "line2" | "city" | "postalCode" | "country">): string {
  return [a.line1, a.line2 ?? "", a.city, a.postalCode.replace(/\s+/g, ""), a.country]
    .map((s) => s.toLowerCase().trim())
    .join("|");
}