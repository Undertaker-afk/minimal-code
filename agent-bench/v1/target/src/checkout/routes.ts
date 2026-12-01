import { readBody } from "../http/body";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import { array, int, object, optional, string, withDefault } from "../util/schema";
import { quoteCheckout, type QuotePorts } from "./quote";

const quoteSchema = object({
  lines: array(object({ sku: string({ min: 1, max: 64 }), qty: int({ min: 1, max: 999 }) }), { max: 100 }),
  discount: withDefault(int({ min: 0 }), 0),
  country: string({ pattern: /^[A-Za-z]{2}$/ }),
  shippingRateId: optional(string({ min: 1, max: 40 })),
  couponCodes: withDefault(array(string({ min: 1, max: 40 }), { max: 10 }), []),
});

export function registerCheckoutRoutes(router: Router, ports: QuotePorts): void {
  router.post("/api/checkout/quote", async (ctx) => {
    const body = await readBody(ctx, quoteSchema);
    return json(quoteCheckout({ ...body, country: body.country.toUpperCase() }, ports));
  });
}
