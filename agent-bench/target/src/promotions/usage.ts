import type { Coupon } from "./coupons";
import type { Promotion } from "./types";

export interface Redemption {
  promotionId: string;
  code?: string;
  customerKey?: string;
  orderId: string;
  at: string;
}

/** Ledger of redemptions; answers usage-limit questions. */
export class UsageLedger {
  private entries: Redemption[] = [];

  record(r: Redemption): void {
    if (this.entries.some((e) => e.orderId === r.orderId && e.promotionId === r.promotionId)) return;
    this.entries.push(r);
  }

  countFor(promotionId: string, customerKey?: string): number {
    return this.entries.filter((e) => e.promotionId === promotionId && (customerKey === undefined || e.customerKey === customerKey)).length;
  }

  codeUsed(code: string): boolean {
    return this.entries.some((e) => e.code === code);
  }

  /** Why the promotion (or coupon) can't be used any more, or undefined if it can. */
  blockReason(p: Promotion, customerKey?: string, coupon?: Coupon): string | undefined {
    if (coupon?.singleUse && this.codeUsed(coupon.code)) return "code has already been used";
    if (p.limits.total !== undefined && this.countFor(p.id) >= p.limits.total) return "promotion is fully redeemed";
    if (customerKey && p.limits.perCustomer !== undefined && this.countFor(p.id, customerKey) >= p.limits.perCustomer)
      return "usage limit per customer reached";
    return undefined;
  }
}
