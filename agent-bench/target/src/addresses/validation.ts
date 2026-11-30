import { DomainError, type FieldIssue } from "../util/result";
import { countryByCode } from "./countries";
import { hasPostalRule } from "./postal-codes";
import type { AddressInput } from "./types";

export type AddressValidationSeverity = "error" | "warning";

export interface AddressValidationIssue {
  path: string;
  message: string;
  severity: AddressValidationSeverity;
  code: string;
}

export interface AddressValidationResult {
  valid: boolean;
  normalized: {
    name: string;
    line1: string;
    line2?: string;
    city: string;
    postalCode: string;
    country: string;
  };
  issues: AddressValidationIssue[];
}

const DISPOSABLE_CITY_TOKENS = new Set(["test", "unknown", "n/a", "na", "none"]);

export function validateAddressInput(input: AddressInput): AddressValidationResult {
  const issues: AddressValidationIssue[] = [];
  const name = clean(input.name);
  const line1 = clean(input.line1);
  const line2 = input.line2 ? clean(input.line2) : undefined;
  const city = clean(input.city);
  const postalCode = clean(input.postalCode);
  const country = clean(input.country).toUpperCase();

  if (!name) issues.push(errIssue("name", "name is required", "name_required"));
  if (name.length > 200) issues.push(errIssue("name", "name is too long", "name_too_long"));
  if (!line1) issues.push(errIssue("line1", "line1 is required", "line1_required"));
  if (line1.length < 3) issues.push(errIssue("line1", "line1 is too short", "line1_too_short"));
  if (line1.length > 200) issues.push(errIssue("line1", "line1 is too long", "line1_too_long"));
  if (line2 && line2.length > 200) issues.push(errIssue("line2", "line2 is too long", "line2_too_long"));
  if (!city) issues.push(errIssue("city", "city is required", "city_required"));
  if (city && DISPOSABLE_CITY_TOKENS.has(city.toLowerCase())) {
    issues.push(warnIssue("city", "city looks like a placeholder", "city_placeholder"));
  }
  if (!country) issues.push(errIssue("country", "country is required", "country_required"));
  if (country && !/^[A-Z]{2}$/.test(country)) {
    issues.push(errIssue("country", "country must be ISO alpha-2", "country_format"));
  } else if (country && !countryByCode(country)) {
    issues.push(errIssue("country", "country is not supported", "country_unsupported"));
  }

  if (!postalCode) {
    issues.push(errIssue("postalCode", "postal code is required", "postal_required"));
  } else if (country && /^[A-Z]{2}$/.test(country) && hasPostalRule(country)) {
    // format checked by normalizePostalCode; here we only flag obvious whitespace issues
    if (postalCode.length > 16) issues.push(errIssue("postalCode", "postal code is too long", "postal_too_long"));
  }

  if (line1 && !/\d/.test(line1) && !/\b(po box|postfach)\b/i.test(line1)) {
    issues.push(warnIssue("line1", "line1 appears to be missing a street number", "line1_missing_number"));
  }
  if (name && name.length < 2) issues.push(warnIssue("name", "name is unusually short", "name_short"));

  const valid = !issues.some((i) => i.severity === "error");
  return {
    valid,
    normalized: { name, line1, line2: line2 && line2.length > 0 ? line2 : undefined, city, postalCode, country },
    issues,
  };
}

export function assertValidAddressInput(input: AddressInput): AddressValidationResult {
  const result = validateAddressInput(input);
  if (!result.valid) {
    const fieldIssues: FieldIssue[] = result.issues
      .filter((i) => i.severity === "error")
      .map((i) => ({ path: i.path, message: i.message }));
    throw DomainError.invalid("address validation failed", fieldIssues);
  }
  return result;
}

function clean(s: string | undefined): string {
  return (s ?? "").trim().replace(/\s+/g, " ");
}

function errIssue(path: string, message: string, code: string): AddressValidationIssue {
  return { path, message, severity: "error", code };
}

function warnIssue(path: string, message: string, code: string): AddressValidationIssue {
  return { path, message, severity: "warning", code };
}
