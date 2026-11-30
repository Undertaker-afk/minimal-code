import type { Router } from "../http/router";
import { readBody } from "../http/body";
import { json } from "../http/respond";
import { DomainError } from "../util/result";
import { array, int, object, optional, string } from "../util/schema";
import type { TaxLineInput } from "./breakdown";
import type { TaxModule } from "./index";

const quoteSchema = object({
  lines: array(
    object({
      sku: optional(string({ min: 1, max: 64 })),
      category: optional(string({ min: 1, max: 64 })),
      unitPrice: optional(int({ min: 0 })),
      qty: int({ min: 1, max: 1000 }),
    }),
    { min: 1, max: 200 },
  ),
  country: string({ pattern: /^[A-Za-z]{2}$/ }),
  discount: optional(int({ min: 0 })),
  vatId: optional(string({ max: 20 })),
});

export function registerTaxRoutes(router: Router, tax: TaxModule): void {
  router.get("/api/tax/rates", () =>
    json(tax.rates.all().map(({ country, standard, reduced }) => ({ country, standard, reduced }))),
  );

  // Lines are either catalog references {sku, qty} or explicit {category, unitPrice, qty}.
  router.post("/api/tax/quote", async (ctx) => {
    const body = await readBody(ctx, quoteSchema);
    const lines: TaxLineInput[] = body.lines.map((l, i) => {
      if (l.sku !== undefined) {
        const p = ctx.deps.catalog.get(l.sku);
        if (!p) throw DomainError.notFound("product", l.sku);
        return { category: p.category, unitPrice: p.price, qty: l.qty };
      }
      if (l.category === undefined || l.unitPrice === undefined)
        throw DomainError.invalid(`lines[${i}] needs sku or category + unitPrice`);
      return { category: l.category, unitPrice: l.unitPrice, qty: l.qty };
    });
    return json(tax.breakdown(lines, body.country, body.discount ?? 0, { vatId: body.vatId }));
  });
}
