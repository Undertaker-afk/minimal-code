import { expect, test } from "bun:test";
import { addBusinessDays, daysBetween, inRange, isoDay, parseIsoDay, startOfMonth, startOfWeek } from "../../src/util/dates";

test("startOfWeek is the Monday, startOfMonth the first", () => {
  expect(isoDay(startOfWeek(new Date("2026-11-29T18:00:00Z")))).toBe("2026-11-23"); // Sunday
  expect(isoDay(startOfWeek(new Date("2026-11-30T00:00:00Z")))).toBe("2026-11-30"); // Monday
  expect(isoDay(startOfMonth(new Date("2026-02-17T10:00:00Z")))).toBe("2026-02-01");
});

test("addBusinessDays skips weekends and holidays", () => {
  const friday = new Date("2026-12-18T15:00:00Z");
  expect(isoDay(addBusinessDays(friday, 1))).toBe("2026-12-21");
  expect(isoDay(addBusinessDays(friday, 3, new Set(["2026-12-22"])))).toBe("2026-12-24");
  expect(isoDay(addBusinessDays(friday, 0))).toBe("2026-12-18");
});

test("parseIsoDay rejects impossible dates", () => {
  expect(isoDay(parseIsoDay("2024-02-29"))).toBe("2024-02-29");
  expect(() => parseIsoDay("2026-02-30")).toThrow(/invalid day/);
  expect(() => parseIsoDay("30.11.2026")).toThrow(/invalid day/);
});

test("daysBetween and inRange", () => {
  expect(daysBetween(new Date("2026-11-01T23:00:00Z"), new Date("2026-11-03T01:00:00Z"))).toBe(2);
  const r = { from: new Date("2026-11-01T00:00:00Z"), to: new Date("2026-11-02T00:00:00Z") };
  expect(inRange(new Date("2026-11-01T12:00:00Z"), r)).toBe(true);
  expect(inRange(r.to, r)).toBe(false);
});
