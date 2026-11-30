import { ApiError, isApiError, type ApiClient } from "../core/api";
import { readJson, writeJson, type KeyValueStorage } from "../core/storage";
import { createStore, type Store } from "../core/store";
import type { Discount, ServerCart } from "../types";

export interface CartLineState {
  sku: string;
  qty: number;
}

export interface AppliedCode {
  code: string;
  title?: string;
  discount?: Discount;
  freeShipping?: boolean;
}

export interface CartState {
  cartId?: string;
  lines: CartLineState[];
  codes: AppliedCode[];
}

export type PromoResult = { ok: true; applied: AppliedCode } | { ok: false; message: string; unavailable?: boolean };

interface ResolvedCode {
  code: string;
  title?: string;
  discount?: Discount;
  freeShipping?: boolean;
}

const KEY = "shopkeep.cart.v1";
export const PROMO_UNAVAILABLE = "Promo codes are not available right now.";
const EMPTY: CartState = { lines: [], codes: [] };

/**
 * The browser copy (lines + codes) is the source of truth. The server cart is a disposable
 * projection: it has no endpoint to remove lines, so shrinking the cart rebuilds it from scratch.
 */
export class CartSync {
  private readonly store: Store<CartState>;
  private queue: Promise<unknown> = Promise.resolve();

  constructor(private readonly api: ApiClient, private readonly storage: KeyValueStorage) {
    this.store = createStore(readJson<CartState>(storage, KEY, EMPTY));
  }

  get state(): CartState {
    return this.store.get();
  }

  subscribe(listener: (s: CartState) => void): () => void {
    return this.store.subscribe(listener);
  }

  count(): number {
    return this.state.lines.reduce((n, l) => n + l.qty, 0);
  }

  qtyOf(sku: string): number {
    return this.state.lines.find((l) => l.sku === sku)?.qty ?? 0;
  }

  couponCodes(): string[] {
    return this.state.codes.map((c) => c.code);
  }

  add(sku: string, qty = 1): Promise<ServerCart> {
    return this.serial(async () => {
      const lines = this.withQty(sku, this.qtyOf(sku) + qty);
      const id = this.state.cartId;
      if (!id) return (await this.rebuild(lines)).cart!;
      try {
        const cart = await this.api.post<ServerCart>(`/carts/${id}/items`, { sku, qty });
        this.commit({ lines });
        return cart;
      } catch (err) {
        if (!isApiError(err, 404)) throw err;
        return (await this.rebuild(lines)).cart!;
      }
    });
  }

  /** Sets an absolute quantity; 0 removes the line. Returns undefined when the cart becomes empty. */
  setQty(sku: string, qty: number): Promise<ServerCart | undefined> {
    const current = this.qtyOf(sku);
    if (qty > current) return this.add(sku, qty - current);
    return this.serial(async () => (await this.rebuild(this.withQty(sku, qty))).cart);
  }

  remove(sku: string): Promise<ServerCart | undefined> {
    return this.setQty(sku, 0);
  }

  /** Current server cart, recreated if the server forgot it (restart, checkout elsewhere). */
  load(): Promise<ServerCart | undefined> {
    return this.serial(async () => {
      const { cartId, lines } = this.state;
      if (!lines.length) return undefined;
      if (cartId) {
        try {
          return await this.api.get<ServerCart>(`/carts/${cartId}`);
        } catch (err) {
          if (!isApiError(err, 404)) throw err;
        }
      }
      return (await this.rebuild(lines)).cart;
    });
  }

  applyCode(input: string): Promise<PromoResult> {
    const code = input.trim();
    return this.serial(async (): Promise<PromoResult> => {
      if (!code) return { ok: false, message: "Enter a code." };
      if (this.state.codes.some((c) => c.code.toLowerCase() === code.toLowerCase())) {
        return { ok: false, message: "That code is already applied." };
      }
      let resolved: ResolvedCode;
      try {
        resolved = await this.api.get<ResolvedCode>(`/api/promotions/codes/${encodeURIComponent(code)}`);
      } catch (err) {
        if (isApiError(err, 404)) return { ok: false, message: /^not found\.?$/i.test(err.message) ? "That code is not valid." : err.message };
        if (isApiError(err) && err.status < 500 && err.status > 0) return { ok: false, message: err.message };
        return { ok: false, message: PROMO_UNAVAILABLE, unavailable: true };
      }
      const applied: AppliedCode = { code: resolved.code ?? code, title: resolved.title, discount: resolved.discount, freeShipping: resolved.freeShipping };
      if (applied.discount) {
        const outcome = await this.postDiscount(applied.discount);
        if (outcome !== true) return outcome;
      }
      this.commit({ codes: [...this.state.codes, applied] });
      return { ok: true, applied };
    });
  }

  removeCode(code: string): Promise<ServerCart | undefined> {
    return this.serial(async () => {
      const codes = this.state.codes.filter((c) => c.code !== code);
      return (await this.rebuild(this.state.lines, codes)).cart;
    });
  }

  /** After a successful checkout the server cart is gone; codes were redeemed. */
  clear(): void {
    this.commit({ cartId: undefined, lines: [], codes: [] });
  }

  private async postDiscount(discount: Discount, retried = false): Promise<true | PromoResult> {
    const id = this.state.cartId ?? (await this.createCart());
    try {
      await this.api.post<ServerCart>(`/carts/${id}/discounts`, discount);
      return true;
    } catch (err) {
      if (!(err instanceof ApiError)) throw err;
      if (err.status === 400 || err.status === 409 || err.status === 422) return { ok: false, message: err.message };
      if (err.status !== 404) throw err;
      // 404 means either the cart expired or this server has no discounts endpoint.
      const cartExists = await this.api.get(`/carts/${id}`).then(() => true, () => false);
      if (cartExists || retried) return { ok: false, message: PROMO_UNAVAILABLE, unavailable: true };
      await this.rebuild(this.state.lines);
      return this.postDiscount(discount, true);
    }
  }

  private async createCart(): Promise<string> {
    const { id } = await this.api.post<{ id: string }>("/carts");
    this.commit({ cartId: id });
    return id;
  }

  /** Fresh server cart with the given lines and codes. Lines/codes the server rejects are dropped. */
  private async rebuild(lines: CartLineState[], codes = this.state.codes): Promise<{ cart?: ServerCart; dropped: string[] }> {
    if (!lines.length) {
      this.commit({ cartId: undefined, lines: [], codes });
      return { cart: undefined, dropped: [] };
    }
    const id = (await this.api.post<{ id: string }>("/carts")).id;
    const kept: CartLineState[] = [];
    const keptCodes: AppliedCode[] = [];
    const dropped: string[] = [];
    let cart: ServerCart | undefined;
    for (const line of lines) {
      try {
        cart = await this.api.post<ServerCart>(`/carts/${id}/items`, line);
        kept.push(line);
      } catch (err) {
        if (!isApiError(err) || err.status === 0) throw err;
        dropped.push(line.sku);
      }
    }
    for (const c of codes) {
      if (!c.discount) {
        keptCodes.push(c);
        continue;
      }
      try {
        cart = await this.api.post<ServerCart>(`/carts/${id}/discounts`, c.discount);
        keptCodes.push(c);
      } catch {
        dropped.push(c.code);
      }
    }
    this.commit({ cartId: id, lines: kept, codes: keptCodes });
    return { cart, dropped };
  }

  private withQty(sku: string, qty: number): CartLineState[] {
    const lines = this.state.lines.filter((l) => l.sku !== sku || qty > 0).map((l) => (l.sku === sku ? { sku, qty } : l));
    if (qty > 0 && !lines.some((l) => l.sku === sku)) lines.push({ sku, qty });
    return lines;
  }

  private commit(patch: Partial<CartState>): void {
    this.store.set((s) => ({ ...s, ...patch }));
    writeJson(this.storage, KEY, this.state);
  }

  /** Mutations run one at a time so rapid clicks cannot interleave server calls. */
  private serial<T>(task: () => Promise<T>): Promise<T> {
    const run = this.queue.then(task, task);
    this.queue = run.catch(() => undefined);
    return run;
  }
}
