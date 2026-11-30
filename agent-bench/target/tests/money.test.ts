import { describe, expect, test } from "bun:test";
import { formatMoney, percentOf, toCents } from "../src/money";

describe("money", () => {
  test("toCents rounds", () => {
    expect(toCents(4.5)).toBe(450);
    expect(toCents(19.99)).toBe(1999);
  });
  test("formatMoney groups thousands", () => {
    expect(formatMoney(0)).toBe("€0.00");
    expect(formatMoney(5)).toBe("€0.05");
    expect(formatMoney(123456)).toBe("€1,234.56");
  });
  test("percentOf rounds half up", () => {
    expect(percentOf(999, 10)).toBe(100);
    expect(percentOf(1000, 15)).toBe(150);
  });
});
