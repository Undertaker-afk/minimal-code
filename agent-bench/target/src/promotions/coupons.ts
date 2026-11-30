import { humanCode } from "../util/ids";
import { DomainError } from "../util/result";

export interface Coupon {
  code: string;
  promotionId: string;
  singleUse: boolean;
  createdAt: string;
}

export const normalizeCode = (code: string): string => code.trim().toUpperCase();

/** Coupon codes, unique case-insensitively, each pointing to one promotion. */
export class CouponBook {
  private coupons = new Map<string, Coupon>();

  constructor(
    private readonly now: () => string,
    private readonly random: () => number = Math.random,
  ) {}

  create(promotionId: string, code: string, opts: { singleUse?: boolean } = {}): Coupon {
    const key = normalizeCode(code);
    if (!/^[A-Z0-9-]{3,32}$/.test(key)) throw DomainError.invalid(`invalid coupon code: ${code}`);
    if (this.coupons.has(key)) throw DomainError.conflict(`coupon code already exists: ${key}`);
    const coupon = { code: key, promotionId, singleUse: opts.singleUse ?? false, createdAt: this.now() };
    this.coupons.set(key, coupon);
    return coupon;
  }

  /** Generates `count` unique single-use codes like `SPRING-7KQ2MX9A`. */
  createBatch(promotionId: string, count: number, prefix: string): Coupon[] {
    const head = normalizeCode(prefix);
    const out: Coupon[] = [];
    while (out.length < count) {
      const code = `${head}-${humanCode(8, this.random)}`;
      if (!this.coupons.has(code)) out.push(this.create(promotionId, code, { singleUse: true }));
    }
    return out;
  }

  get(code: string): Coupon | undefined {
    return this.coupons.get(normalizeCode(code));
  }

  forPromotion(promotionId: string): Coupon[] {
    return [...this.coupons.values()].filter((c) => c.promotionId === promotionId);
  }
}
