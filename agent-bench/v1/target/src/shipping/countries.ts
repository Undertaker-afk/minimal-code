import { shippableCountryCodes, zoneOf, type ZoneId } from "./zones";

export interface Country {
  code: string;
  name: string;
  zone: ZoneId;
}

const NAMES: Record<string, string> = {
  AT: "Austria", BE: "Belgium", BG: "Bulgaria", CH: "Switzerland", CY: "Cyprus", CZ: "Czechia",
  DE: "Germany", DK: "Denmark", EE: "Estonia", ES: "Spain", FI: "Finland", FR: "France",
  GB: "United Kingdom", GR: "Greece", HR: "Croatia", HU: "Hungary", IE: "Ireland", IT: "Italy",
  LT: "Lithuania", LU: "Luxembourg", LV: "Latvia", MT: "Malta", NL: "Netherlands", NO: "Norway",
  PL: "Poland", PT: "Portugal", RO: "Romania", SE: "Sweden", SI: "Slovenia", SK: "Slovakia",
};

/** Every country we ship to, sorted by name. */
export const COUNTRIES: readonly Country[] = shippableCountryCodes()
  .map((code) => ({ code, name: NAMES[code] ?? code, zone: zoneOf(code)! }))
  .sort((a, b) => a.name.localeCompare(b.name));

export function countryByCode(code: string): Country | undefined {
  const upper = code.trim().toUpperCase();
  return COUNTRIES.find((c) => c.code === upper);
}
