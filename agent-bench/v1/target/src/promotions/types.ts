import type { CartLine } from "../discounts";
import type { Cents } from "../money";

export type Condition =
  | { type: "min_subtotal"; amount: Cents }
  | { type: "category_in_cart"; category: string }
  | { type: "sku_qty"; sku: string; minQty: number }
  | { type: "customer_segment"; segment: string }
  | { type: "first_order" }
  | { type: "schedule"; schedule: Schedule }
  | { type: "all"; conditions: Condition[] }
  | { type: "any"; conditions: Condition[] }
  | { type: "not"; condition: Condition };

export type Action =
  | { type: "percent_off"; percent: number; category?: string }
  | { type: "amount_off"; amount: Cents }
  | { type: "free_shipping" };

/** Time window in UTC. Weekdays use `Date.getUTCDay()` numbering (0 = Sunday). Hours are [from, to). */
export interface Schedule {
  startsAt?: string;
  endsAt?: string;
  weekdays?: number[];
  hours?: { from: number; to: number };
}

export interface UsageLimits {
  total?: number;
  perCustomer?: number;
}

export interface Promotion {
  id: string;
  title: string;
  description: string;
  condition?: Condition;
  action: Action;
  schedule?: Schedule;
  /** Higher runs first and wins ties between non-stackable promotions. */
  priority: number;
  stackable: boolean;
  active: boolean;
  /** Coupon-only promotions apply only when one of their codes is presented. */
  requiresCoupon: boolean;
  limits: UsageLimits;
  createdAt: string;
}

/** Everything a condition or action may look at. */
export interface PromoContext {
  lines: CartLine[];
  subtotal: Cents;
  now: Date;
  customerId?: string;
  segment?: string;
  orderCount: number;
}

export interface AppliedPromotion {
  promotion: Promotion;
  savings: Cents;
  freeShipping: boolean;
  code?: string;
}

export type CustomerContextPort = (customerId: string) => { segment?: string; orderCount: number };
