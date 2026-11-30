import { expect, test } from "bun:test";
import { formatMoney } from "../../src/money";

test("negative amounts", () => {
  expect(formatMoney(-150)).toBe("-€1.50");
  expect(formatMoney(-5)).toBe("-€0.05");
  expect(formatMoney(-100)).toBe("-€1.00");
  expect(formatMoney(-123456789)).toBe("-€1,234,567.89");
});

test("positive amounts unchanged", () => {
  expect(formatMoney(0)).toBe("€0.00");
  expect(formatMoney(99)).toBe("€0.99");
  expect(formatMoney(100000)).toBe("€1,000.00");
});
