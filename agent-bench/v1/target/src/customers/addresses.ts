import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import { normalizePostalCode } from "./postal-codes";
import type { Address, AddressInput } from "./types";
import { normalizeName } from "./validation";

export const MAX_ADDRESSES = 10;

/**
 * Address book per customer. Exactly one address is the default whenever the book is
 * non-empty: the first address becomes default, and removing the default promotes the next one.
 */
export class AddressBook {
  private books = new Map<string, Address[]>();
  private ids = new IdSequence("adr");

  list(customerId: string): Address[] {
    return (this.books.get(customerId) ?? []).map((a) => ({ ...a }));
  }

  add(customerId: string, input: AddressInput): Address {
    const book = this.books.get(customerId) ?? [];
    if (book.length >= MAX_ADDRESSES) throw DomainError.conflict(`at most ${MAX_ADDRESSES} addresses per customer`);
    const address: Address = { id: this.ids.take(), ...clean(input), isDefault: book.length === 0 || input.isDefault === true };
    if (address.isDefault) book.forEach((a) => (a.isDefault = false));
    book.push(address);
    this.books.set(customerId, book);
    return { ...address };
  }

  update(customerId: string, id: string, input: AddressInput): Address {
    const book = this.books.get(customerId) ?? [];
    const idx = book.findIndex((a) => a.id === id);
    if (idx < 0) throw DomainError.notFound("address", id);
    const wasDefault = book[idx].isDefault;
    const next: Address = { id, ...clean(input), isDefault: wasDefault || input.isDefault === true };
    if (next.isDefault && !wasDefault) book.forEach((a) => (a.isDefault = false));
    book[idx] = next;
    return { ...next };
  }

  remove(customerId: string, id: string): void {
    const book = this.books.get(customerId) ?? [];
    const idx = book.findIndex((a) => a.id === id);
    if (idx < 0) throw DomainError.notFound("address", id);
    const [removed] = book.splice(idx, 1);
    if (removed.isDefault && book.length) book[0].isDefault = true;
  }

  removeAll(customerId: string): number {
    const n = this.books.get(customerId)?.length ?? 0;
    this.books.delete(customerId);
    return n;
  }
}

function clean(input: AddressInput): Omit<Address, "id" | "isDefault"> {
  const country = input.country.trim().toUpperCase();
  if (!/^[A-Z]{2}$/.test(country)) throw DomainError.invalid("country must be an ISO 3166 alpha-2 code", [{ path: "country", message: "must be an ISO-2 code" }]);
  const out: Omit<Address, "id" | "isDefault"> = {
    name: normalizeName(input.name),
    line1: input.line1.trim(),
    city: input.city.trim(),
    postalCode: normalizePostalCode(country, input.postalCode),
    country,
  };
  if (input.label?.trim()) out.label = input.label.trim();
  if (input.line2?.trim()) out.line2 = input.line2.trim();
  return out;
}
