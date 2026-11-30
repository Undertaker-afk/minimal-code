import type { Address, Customer, Segment } from "./types";

export interface CustomerExport {
  exportedAt: string;
  customer: Customer;
  segment: Segment;
  addresses: Address[];
  [extra: string]: unknown;
}

/** GDPR Art. 15/20 data export. Extras from other domains are merged without overriding core keys. */
export function buildExport(
  customer: Customer,
  addresses: Address[],
  segment: Segment,
  extras: Record<string, unknown>,
  at: string,
): CustomerExport {
  return { ...extras, exportedAt: at, customer: { ...customer }, segment, addresses };
}

/** Replaces personal data with placeholders; the id stays so orders and ledgers remain consistent. */
export function anonymize(customer: Customer, at: string): Customer {
  return {
    id: customer.id,
    email: `erased+${customer.id}@invalid.example`,
    name: "Erased customer",
    marketingOptIn: false,
    createdAt: customer.createdAt,
    erasedAt: at,
  };
}
