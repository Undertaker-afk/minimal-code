import type { Country, ZoneId } from "./types";

const COUNTRY_ZONES: Readonly<Record<string, ZoneId>> = {
  DE: "domestic", AT: "eu1", BE: "eu1", CZ: "eu1", DK: "eu1", FR: "eu1", LU: "eu1", NL: "eu1", PL: "eu1",
  BG: "eu2", CY: "eu2", EE: "eu2", ES: "eu2", FI: "eu2", GR: "eu2", HR: "eu2", HU: "eu2",
  IE: "eu2", IT: "eu2", LT: "eu2", LV: "eu2", MT: "eu2", PT: "eu2", RO: "eu2", SE: "eu2", SI: "eu2", SK: "eu2",
  CH: "non_eu", GB: "non_eu", NO: "non_eu",
};

const NAMES: Record<string, string> = {
  AT: "Austria", BE: "Belgium", BG: "Bulgaria", CH: "Switzerland", CY: "Cyprus",
  CZ: "Czechia", DE: "Germany", DK: "Denmark", EE: "Estonia", ES: "Spain",
  FI: "Finland", FR: "France", GB: "United Kingdom", GR: "Greece", HR: "Croatia",
  HU: "Hungary", IE: "Ireland", IT: "Italy", LT: "Lithuania", LU: "Luxembourg",
  LV: "Latvia", MT: "Malta", NL: "Netherlands", NO: "Norway", PL: "Poland",
  PT: "Portugal", RO: "Romania", SE: "Sweden", SI: "Slovenia", SK: "Slovakia",
};

export const COUNTRIES: readonly Country[] = Object.freeze(
  Object.entries(COUNTRY_ZONES)
    .map(([code, zone]) => ({ code, name: NAMES[code] ?? code, zone }))
    .sort((a, b) => a.name.localeCompare(b.name)),
);

export function countryByCode(code: string): Country | undefined {
  const upper = code.trim().toUpperCase();
  return COUNTRIES.find((c) => c.code === upper);
}

export function zoneOf(country: string): ZoneId | undefined {
  return COUNTRY_ZONES[country.trim().toUpperCase()];
}

export function shippableCountryCodes(): string[] {
  return Object.keys(COUNTRY_ZONES);
}