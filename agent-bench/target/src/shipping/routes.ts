import type { Router } from "../http/router";
import { readBody } from "../http/body";
import { json } from "../http/respond";
import { DomainError } from "../util/result";
import { array, int, object, string } from "../util/schema";
import type { AppDeps } from "../server";
import { COUNTRIES, countryByCode } from "./countries";
import { packLines } from "./parcel";
import type { ShippingInput, ShippingRate } from "./quote";

const ratesBody = object({
  country: string({ min: 2, max: 2 }),
  lines: array(object({ sku: string({ min: 1 }), qty: int({ min: 1, max: 999 }) }), { min: 1, max: 100 }),
});

/** Resolves `{sku, qty}` lines against the catalog; unknown skus are a validation error. */
function catalogLines(deps: AppDeps, lines: { sku: string; qty: number }[]): ShippingInput["lines"] {
  const missing = lines.flatMap((l, i) => (deps.catalog.get(l.sku) ? [] : [{ path: `lines[${i}].sku`, message: `unknown product ${l.sku}` }]));
  if (missing.length) throw DomainError.invalid("unknown products in request", missing);
  return lines.map((l) => {
    const p = deps.catalog.get(l.sku)!;
    return { sku: p.sku, category: p.category, unitPrice: p.price, qty: l.qty };
  });
}

export function registerShippingRoutes(router: Router, quote: (input: ShippingInput) => ShippingRate[]): void {
  router.get("/api/shipping/countries", () => json(COUNTRIES));

  router.post("/api/shipping/rates", async (ctx) => {
    const body = await readBody(ctx, ratesBody);
    const country = countryByCode(body.country);
    if (!country) throw DomainError.invalid(`we do not ship to ${body.country}`, [{ path: "country", message: "not a shipping destination" }]);
    const lines = catalogLines(ctx.deps, body.lines);
    return json({ rates: quote({ country: country.code, lines }), weightGrams: packLines(lines).weightGrams });
  });
}
