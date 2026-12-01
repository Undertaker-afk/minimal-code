import { expect, test } from "bun:test";
import { AddressBook } from "../../src/customers/addresses";
import { normalizePostalCode } from "../../src/customers/postal-codes";
import { SegmentEngine } from "../../src/customers/segments";
import { normalizeEmail, normalizePhone } from "../../src/customers/validation";

test("email normalisation", () => {
  expect(normalizeEmail("  Bob@Example.COM ")).toBe("bob@example.com");
  expect(() => normalizeEmail("not-an-email")).toThrow("email");
});

test("phone normalisation to E.164", () => {
  expect(normalizePhone("030 / 123 456-78")).toBe("+493012345678");
  expect(normalizePhone("0043 1 234 5678")).toBe("+4312345678");
  expect(normalizePhone("+33 (1) 23 45 67 89")).toBe("+33123456789");
  expect(normalizePhone("06 12 34 56 78", "FR")).toBe("+33612345678");
  expect(() => normalizePhone("12")).toThrow("phone");
  expect(() => normalizePhone("0123456", "ZZ")).toThrow("phone");
});

test("postal codes per country", () => {
  expect(normalizePostalCode("DE", "10115")).toBe("10115");
  expect(() => normalizePostalCode("DE", "1011")).toThrow("e.g. 10115");
  expect(normalizePostalCode("NL", "1012ab")).toBe("1012 AB");
  expect(() => normalizePostalCode("NL", "1012 SS")).toThrow();
  expect(normalizePostalCode("PL", "00950")).toBe("00-950");
  expect(normalizePostalCode("SE", "11455")).toBe("114 55");
  expect(normalizePostalCode("IE", "d02x285")).toBe("D02 X285");
  expect(() => normalizePostalCode("ES", "53001")).toThrow();
  expect(() => normalizePostalCode("AT", "0100")).toThrow();
  expect(normalizePostalCode("US", "94103-1234")).toBe("94103-1234");
  expect(() => normalizePostalCode("US", "!")).toThrow();
});

const addr = { name: "Ada", line1: "Main St 1", city: "Berlin", postalCode: "10115", country: "de" };

test("address book keeps exactly one default", () => {
  const book = new AddressBook();
  const a = book.add("c", addr);
  const b = book.add("c", { ...addr, label: "Work" });
  expect([a.isDefault, b.isDefault]).toEqual([true, false]);
  expect(a.country).toBe("DE");
  book.update("c", b.id, { ...addr, isDefault: true });
  expect(book.list("c").map((x) => x.isDefault)).toEqual([false, true]);
  book.remove("c", b.id);
  expect(book.list("c")).toEqual([{ ...a, isDefault: true }]);
  expect(() => book.remove("c", "adr_99")).toThrow("not found");
});

test("address book caps entries per customer", () => {
  const book = new AddressBook();
  for (let i = 0; i < 10; i++) book.add("c", addr);
  expect(() => book.add("c", addr)).toThrow("at most 10");
});

test("segment rules", () => {
  const engine = new SegmentEngine();
  const now = new Date("2026-06-01T00:00:00Z");
  expect(engine.classify({ count: 0, total: 0 }, now)).toBe("new");
  expect(engine.classify({ count: 1, total: 3000, lastOrderAt: "2026-05-01T00:00:00Z" }, now)).toBe("new");
  expect(engine.classify({ count: 3, total: 9000, lastOrderAt: "2026-05-01T00:00:00Z" }, now)).toBe("regular");
  expect(engine.classify({ count: 2, total: 60000, lastOrderAt: "2026-05-01T00:00:00Z" }, now)).toBe("vip");
  expect(engine.classify({ count: 12, total: 90000, lastOrderAt: "2025-10-01T00:00:00Z" }, now)).toBe("dormant");
});
