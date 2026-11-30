/** VAT rates in percent. `reduced` is the rate member states apply to everyday food and drink. */
export interface CountryRates {
  country: string;
  name: string;
  standard: number;
  reduced: number;
}

// country, name, standard, reduced (food) — EU-27, as applicable in 2026
const TABLE: [string, string, number, number][] = [
  ["AT", "Austria", 20, 10],
  ["BE", "Belgium", 21, 6],
  ["BG", "Bulgaria", 20, 9],
  ["CY", "Cyprus", 19, 5],
  ["CZ", "Czechia", 21, 12],
  ["DE", "Germany", 19, 7],
  ["DK", "Denmark", 25, 25],
  ["EE", "Estonia", 24, 9],
  ["ES", "Spain", 21, 10],
  ["FI", "Finland", 25.5, 13.5],
  ["FR", "France", 20, 5.5],
  ["GR", "Greece", 24, 13],
  ["HR", "Croatia", 25, 5],
  ["HU", "Hungary", 27, 18],
  ["IE", "Ireland", 23, 13.5],
  ["IT", "Italy", 22, 10],
  ["LT", "Lithuania", 21, 9],
  ["LU", "Luxembourg", 17, 3],
  ["LV", "Latvia", 21, 12],
  ["MT", "Malta", 18, 5],
  ["NL", "Netherlands", 21, 9],
  ["PL", "Poland", 23, 5],
  ["PT", "Portugal", 23, 6],
  ["RO", "Romania", 21, 11],
  ["SE", "Sweden", 25, 12],
  ["SI", "Slovenia", 22, 9.5],
  ["SK", "Slovakia", 23, 19],
];

export const EU_RATES: readonly CountryRates[] = TABLE.map(([country, name, standard, reduced]) => ({ country, name, standard, reduced }));

const BY_COUNTRY = new Map(EU_RATES.map((r) => [r.country, r]));

export function ratesFor(country: string): CountryRates | undefined {
  return BY_COUNTRY.get(country.toUpperCase());
}

export const isEuCountry = (country: string): boolean => BY_COUNTRY.has(country.toUpperCase());
