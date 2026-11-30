import { h } from "../core/dom";
import type { Address, Country } from "../types";
import { field, selectField } from "./field";

export type AddressInput = Omit<Address, "id" | "isDefault" | "label"> & { label?: string };

const FALLBACK_COUNTRIES: Country[] = [
  { code: "DE", name: "Germany", zone: "domestic" },
  { code: "AT", name: "Austria", zone: "eu-1" },
  { code: "FR", name: "France", zone: "eu-1" },
  { code: "NL", name: "Netherlands", zone: "eu-1" },
  { code: "IE", name: "Ireland", zone: "eu-2" },
];

/** `/api/shipping/countries`, with a short built-in list if shipping is unavailable. */
export async function loadCountries(get: (path: string) => Promise<Country[]>): Promise<Country[]> {
  try {
    const list = await get("/api/shipping/countries");
    return list.length ? [...list].sort((a, b) => a.name.localeCompare(b.name)) : FALLBACK_COUNTRIES;
  } catch {
    return FALLBACK_COUNTRIES;
  }
}

/** Address fields (no <form>), so it can sit inside checkout or account forms. */
export function addressFields(countries: Country[], value: Partial<Address> = {}, onCountry?: (code: string) => void): HTMLElement {
  return h(
    "fieldset",
    { class: "fieldset" },
    h("legend", null, "Address"),
    field({ label: "Full name", name: "name", value: value.name, autocomplete: "name", required: true }),
    field({ label: "Street and number", name: "line1", value: value.line1, autocomplete: "address-line1", required: true }),
    field({ label: "Apartment, suite (optional)", name: "line2", value: value.line2, autocomplete: "address-line2" }),
    h(
      "div",
      { class: "field-row" },
      field({ label: "Postal code", name: "postalCode", value: value.postalCode, autocomplete: "postal-code", required: true }),
      field({ label: "City", name: "city", value: value.city, autocomplete: "address-level2", required: true }),
    ),
    selectField({
      label: "Country",
      name: "country",
      value: value.country ?? "DE",
      required: true,
      options: countries.map((c) => ({ value: c.code, label: c.name })),
      onChange: (e) => onCountry?.((e.target as HTMLSelectElement).value),
    }),
  );
}

export function addressFromForm(values: Record<string, string>): AddressInput {
  return {
    name: values.name,
    line1: values.line1,
    line2: values.line2 || undefined,
    city: values.city,
    postalCode: values.postalCode,
    country: values.country,
    label: values.label || undefined,
  };
}

export function formatAddress(a: { name?: string; line1: string; line2?: string; postalCode: string; city: string; country: string }): HTMLElement {
  return h("address", { class: "address" }, [a.name, a.line1, a.line2, `${a.postalCode} ${a.city}`, a.country].filter(Boolean).map((line) => h("span", null, line!)));
}
