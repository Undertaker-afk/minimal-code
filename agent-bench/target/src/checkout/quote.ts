import type { Catalog } from "../catalog";
import type { Cents } from "../money";
import type { ShippingLine, ShippingRate } from "../shipping";
import type { TaxBreakdown } from "../tax";
import { DomainError } from "../util/result";

export interface QuoteInput {
  lines: { sku: string; qty: number }[];
  /** Discount the core cart reports (`totals.discount`), applied before shipping. */
  discount: Cents;
  country: string;
  shippingRateId?: string;
  couponCodes: string[];
}

export interface CheckoutQuote {
  subtotal: Cents;
  discount: Cents;
  goodsTotal: Cents;
  rates: ShippingRate[];
  shipping: ShippingRate | null;
  shippingPrice: Cents;
  freeShipping: boolean;
  tax: TaxBreakdown;
  grandTotal: Cents;
}

/** What the quote needs from the shipping, tax and promotions domains. */
export interface QuotePorts {
  catalog: Catalog;
  rates(country: string, lines: ShippingLine[]): ShippingRate[];
  taxBreakdown(lines: ShippingLine[], country: string, discount: Cents): TaxBreakdown;
  isFreeShipping(input: { lines: ShippingLine[]; goodsTotal: Cents; country: string; couponCodes: string[] }): boolean;
}

/**
 * Prices a prospective order: goods from the catalog, the cart's discount, the chosen (or
 * cheapest) shipping rate, and the VAT contained in the goods. Prices are VAT-inclusive, so the
 * grand total is goods after discount plus shipping.
 */
export function quoteCheckout(input: QuoteInput, ports: QuotePorts): CheckoutQuote {
  const lines: ShippingLine[] = input.lines.map(({ sku, qty }) => {
    const p = ports.catalog.get(sku);
    if (!p) throw DomainError.notFound("product", sku);
    return { sku, category: p.category, unitPrice: p.price, qty };
  });
  const subtotal = lines.reduce((a, l) => a + l.unitPrice * l.qty, 0);
  const discount = Math.min(input.discount, subtotal);
  const goodsTotal = subtotal - discount;

  const rates = lines.length ? ports.rates(input.country, lines) : [];
  const shipping = input.shippingRateId ? rates.find((r) => r.id === input.shippingRateId) ?? null : rates[0] ?? null;
  if (input.shippingRateId && !shipping) {
    throw new DomainError("unprocessable", `shipping rate ${input.shippingRateId} is not available for ${input.country}`);
  }
  const freeShipping = lines.length > 0 && ports.isFreeShipping({ lines, goodsTotal, country: input.country, couponCodes: input.couponCodes });
  const shippingPrice = shipping && !freeShipping ? shipping.price : 0;
  const tax = ports.taxBreakdown(lines, input.country, discount);

  return { subtotal, discount, goodsTotal, rates, shipping, shippingPrice, freeShipping, tax, grandTotal: goodsTotal + shippingPrice };
}
