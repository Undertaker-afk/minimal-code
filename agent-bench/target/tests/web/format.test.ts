import { describe, expect, test } from "bun:test";
import { formatPrice, humanize, parseEuros } from "../../src/web/client/core/format";
import { groupCardNumber, luhnValid, parseExpiry } from "../../src/web/client/services/card";
import { imageFor } from "../../src/web/client/services/images";
import { pageWindow } from "../../src/web/client/components/pagination";
import { safeNext } from "../../src/web/client/pages/login";

describe("formatPrice", () => {
  test("formats cents as EUR in en-IE by default", () => {
    expect(formatPrice(123456)).toBe("€1,234.56");
    expect(formatPrice(5)).toBe("€0.05");
    expect(formatPrice(0)).toBe("€0.00");
  });

  test("respects the locale", () => {
    expect(formatPrice(123456, "de-DE").replace(/\s/g, " ")).toBe("1.234,56 €");
  });
});

describe("small pure helpers", () => {
  test("parseEuros accepts comma decimals and rejects junk", () => {
    expect(parseEuros("12,50")).toBe(1250);
    expect(parseEuros(" 3 ")).toBe(300);
    expect(parseEuros("")).toBeUndefined();
    expect(parseEuros("-1")).toBeUndefined();
  });

  test("humanize", () => {
    expect(humanize("pending_payment")).toBe("Pending payment");
  });

  test("card helpers", () => {
    expect(luhnValid("4242 4242 4242 4242")).toBe(true);
    expect(luhnValid("4242 4242 4242 4241")).toBe(false);
    expect(groupCardNumber("4000000000000002")).toBe("4000 0000 0000 0002");
    const now = new Date("2026-11-30T00:00:00Z");
    expect(parseExpiry("12/26", now)).toEqual({ expMonth: 12, expYear: 2026 });
    expect(parseExpiry("10/26", now)).toBeUndefined();
    expect(parseExpiry("13/30", now)).toBeUndefined();
  });

  test("category images fall back to generic", () => {
    expect(imageFor("Tea")).toBe("/assets/img/tea.svg");
    expect(imageFor("garden")).toBe("/assets/img/generic.svg");
  });

  test("pageWindow shows neighbours with gaps", () => {
    expect(pageWindow(5, 10)).toEqual([1, null, 4, 5, 6, null, 10]);
    expect(pageWindow(1, 3)).toEqual([1, 2, 3]);
  });

  test("safeNext only allows same-site paths", () => {
    expect(safeNext("/admin/orders")).toBe("/admin/orders");
    expect(safeNext("//evil.example")).toBe("/account");
    expect(safeNext("https://evil.example")).toBe("/account");
    expect(safeNext(null)).toBe("/account");
  });
});
