/**
 * Shipping zones as seen from the warehouse in Germany. Prices and transit times are
 * defined per zone, never per country.
 */
export type ZoneId = "domestic" | "eu1" | "eu2" | "non_eu";

export const ZONE_IDS: readonly ZoneId[] = ["domestic", "eu1", "eu2", "non_eu"];

const MEMBERS: Record<ZoneId, readonly string[]> = {
  domestic: ["DE"],
  /** Direct neighbours and Benelux: reached by road within a day or two. */
  eu1: ["AT", "BE", "CZ", "DK", "FR", "LU", "NL", "PL"],
  eu2: ["BG", "CY", "EE", "ES", "FI", "GR", "HR", "HU", "IE", "IT", "LT", "LV", "MT", "PT", "RO", "SE", "SI", "SK"],
  /** Outside the EU customs union. */
  non_eu: ["CH", "GB", "NO"],
};

const ZONE_BY_COUNTRY = new Map<string, ZoneId>(
  ZONE_IDS.flatMap((zone) => MEMBERS[zone].map((code) => [code, zone] as const)),
);

export function zoneOf(country: string): ZoneId | undefined {
  return ZONE_BY_COUNTRY.get(country.trim().toUpperCase());
}

export function shippableCountryCodes(): string[] {
  return [...ZONE_BY_COUNTRY.keys()];
}
