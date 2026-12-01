import type { Cents } from "../money";

export type Segment = "new" | "regular" | "vip" | "dormant";

export interface Customer {
  id: string;
  email: string;
  name: string;
  phone?: string;
  marketingOptIn: boolean;
  createdAt: string;
  /** Set once the customer was erased (GDPR); the record is kept anonymized for bookkeeping. */
  erasedAt?: string;
  segment?: Segment;
}

export interface Address {
  id: string;
  label?: string;
  name: string;
  line1: string;
  line2?: string;
  city: string;
  postalCode: string;
  /** ISO 3166-1 alpha-2, upper case. */
  country: string;
  isDefault: boolean;
}

export type AddressInput = Omit<Address, "id" | "isDefault"> & { isDefault?: boolean };

export interface NewCustomer {
  email: string;
  name: string;
  phone?: string;
  marketingOptIn?: boolean;
}

export interface CustomerPatch {
  name?: string;
  /** An empty string removes the phone number. */
  phone?: string;
  marketingOptIn?: boolean;
}

export interface OrderStats {
  count: number;
  total: Cents;
  lastOrderAt?: string;
}

/** Callbacks into domains that customers depend on but does not own. */
export interface CustomersPorts {
  orderStats?: (customerId: string) => OrderStats;
  exportExtras?: (customerId: string) => Record<string, unknown>;
}
