import { CORE_DESCRIPTIONS, DEMO_PRODUCTS } from "./demo-catalog";

const descriptions = new Map<string, string>([
  ...Object.entries(CORE_DESCRIPTIONS).map(([sku, c]) => [sku, c.description] as const),
  ...DEMO_PRODUCTS.map((p) => [p.sku, p.description] as const),
]);

/** Marketing copy for a product, if the demo catalog has any. */
export function productDescription(sku: string): string | undefined {
  return descriptions.get(sku);
}
