import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createPlatform } from "../../src/platform/platform";
import { ManualClock } from "../../src/util/clock";
import { Router } from "../../src/http/router";
import { allocate, vatFromGross } from "../../src/tax/rounding";
import { calcLineTotals, createTaxModule, isReverseCharge, parseVatId } from "../../src/tax";
import { EU_RATES } from "../../src/tax/rates";
import { rateClassOf } from "../../src/tax/categories";

const tax = createTaxModule(createPlatform(createDeps(), { clock: new ManualClock() }));

describe("rates", () => {
  test("covers all 27 member states once", () => {
    expect(EU_RATES).toHaveLength(27);
    expect(new Set(EU_RATES.map((r) => r.country)).size).toBe(27);
    expect(tax.rates.forCountry("de")).toMatchObject({ standard: 19, reduced: 7 });
  });

  test("food categories are reduced, others standard", () => {
    expect(rateClassOf("Tea")).toBe("reduced");
    expect(rateClassOf("kitchen")).toBe("standard");
    expect(tax.rates.rateFor("coffee", "FR")).toBe(5.5);
    expect(tax.rates.rateFor("coffee", "US")).toBeUndefined();
  });
});

describe("rounding", () => {
  test("largest remainder allocation sums exactly", () => {
    expect(allocate(100, [1, 1, 1])).toEqual([34, 33, 33]);
    expect(allocate(7, [333, 333, 334])).toEqual([2, 2, 3]);
    const shares = allocate(999, [1999, 450, 12, 7777]);
    expect(shares.reduce((a, b) => a + b, 0)).toBe(999);
  });

  test("zero weights and zero totals", () => {
    expect(allocate(0, [0, 0])).toEqual([0, 0]);
    expect(allocate(5, [])).toEqual([]);
    expect(() => allocate(5, [0])).toThrow();
  });

  test("vat from gross", () => {
    expect(vatFromGross(1190, 19)).toBe(190);
    expect(vatFromGross(107, 7)).toBe(7);
  });
});

describe("calcLineTotals", () => {
  test("distributes discount and keeps net + vat = gross per line", () => {
    const lines = calcLineTotals(
      [
        { unitPrice: 1000, qty: 1, rate: 19 },
        { unitPrice: 333, qty: 3, rate: 7 },
      ],
      101,
    );
    expect(lines.reduce((a, l) => a + l.gross, 0)).toBe(1999 - 101);
    for (const l of lines) expect(l.net + l.vat).toBe(l.gross);
  });

  test("discount larger than subtotal is capped", () => {
    const [l] = calcLineTotals([{ unitPrice: 500, qty: 1, rate: 19 }], 900);
    expect(l).toEqual({ rate: 19, net: 0, vat: 0, gross: 0 });
  });
});

describe("breakdown", () => {
  const lines = [
    { category: "tea", unitPrice: 1070, qty: 2 },
    { category: "kitchen", unitPrice: 2380, qty: 1 },
  ];

  test("domestic consumer sale uses destination rates", () => {
    const b = tax.breakdown(lines, "DE", 0);
    expect(b).toMatchObject({ gross: 4520, vat: 140 + 380, net: 4000, reverseCharge: false });
    expect(b.lines.map((l) => l.rate)).toEqual([7, 19]);
  });

  test("totals stay consistent with a discount", () => {
    const b = tax.breakdown(lines, "AT", 333);
    expect(b.gross).toBe(4520 - 333);
    expect(b.net + b.vat).toBe(b.gross);
    expect(b.lines.map((l) => l.rate)).toEqual([10, 20]);
  });

  test("reverse charge for EU business outside home country", () => {
    const b = tax.breakdown(lines, "FR", 0, { vatId: "FR12345678901" });
    expect(b.reverseCharge).toBe(true);
    expect(b.vat).toBe(0);
    expect(b.gross).toBe(4000);
  });

  test("no reverse charge at home or with a foreign id", () => {
    expect(tax.breakdown(lines, "DE", 0, { vatId: "DE123456789" }).reverseCharge).toBe(false);
    expect(tax.breakdown(lines, "FR", 0, { vatId: "NL123456789B01" }).reverseCharge).toBe(false);
  });

  test("non-EU destination is zero-rated", () => {
    const b = tax.breakdown(lines, "CH", 0);
    expect(b).toMatchObject({ vat: 0, gross: 4000, reverseCharge: false });
  });

  test("rejects malformed country", () => {
    expect(() => tax.breakdown(lines, "Germany", 0)).toThrow("invalid country");
  });
});

describe("VAT ids", () => {
  test("parses per-country formats", () => {
    expect(parseVatId("DE 123 456 789")).toEqual({ country: "DE", number: "123456789" });
    expect(parseVatId("EL123456789")?.country).toBe("GR");
    expect(parseVatId("ATU12345678")?.country).toBe("AT");
    expect(parseVatId("DE12345")).toBeUndefined();
    expect(parseVatId("XX123456789")).toBeUndefined();
  });

  test("reverse charge rule", () => {
    expect(isReverseCharge("ATU12345678", "AT", "DE")).toBe(true);
    expect(isReverseCharge(undefined, "AT", "DE")).toBe(false);
    expect(isReverseCharge("ATU12345678", "DE", "DE")).toBe(false);
  });
});

describe("routes", () => {
  const deps = createDeps();
  const router = new Router();
  tax.register(router);
  const call = (method: string, path: string, body?: unknown) => {
    const url = new URL(`http://x${path}`);
    const req = new Request(url, { method, body: body === undefined ? undefined : JSON.stringify(body) });
    return router.handle({ req, url, query: url.searchParams, deps, requestId: "t" }) as Promise<Response>;
  };

  test("GET /api/tax/rates", async () => {
    const res = await call("GET", "/api/tax/rates");
    const rows = (await res.json()) as { country: string; standard: number; reduced: number }[];
    expect(rows).toHaveLength(27);
    expect(rows.find((r) => r.country === "IT")).toEqual({ country: "IT", standard: 22, reduced: 10 });
  });

  test("POST /api/tax/quote with explicit and catalog lines", async () => {
    const sku = deps.catalog.all()[0];
    const res = await call("POST", "/api/tax/quote", {
      country: "NL",
      lines: [{ category: "snacks", unitPrice: 109, qty: 1 }, ...(sku ? [{ sku: sku.sku, qty: 1 }] : [])],
    });
    expect(res.status).toBe(200);
    const b = (await res.json()) as { gross: number; lines: unknown[] };
    expect(b.lines).toHaveLength(sku ? 2 : 1);
    expect(b.gross).toBe(109 + (sku?.price ?? 0));
  });

  test("POST /api/tax/quote validates input", async () => {
    expect((await call("POST", "/api/tax/quote", { country: "DE", lines: [{ qty: 1 }] })).status).toBe(400);
    expect((await call("POST", "/api/tax/quote", { country: "DE", lines: [{ sku: "nope", qty: 1 }] })).status).toBe(404);
  });
});
