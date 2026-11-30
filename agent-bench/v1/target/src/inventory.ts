/** Something that persists stock changes, e.g. a database. May be slow. */
export interface StockWriter {
  write(sku: string, available: number): Promise<void>;
}

export const noopWriter: StockWriter = { async write() {} };

export class Inventory {
  private stock = new Map<string, number>();

  constructor(private readonly writer: StockWriter = noopWriter) {}

  setStock(sku: string, qty: number): void {
    if (!Number.isInteger(qty) || qty < 0) throw new Error("qty must be a non-negative integer");
    this.stock.set(sku, qty);
  }

  available(sku: string): number {
    return this.stock.get(sku) ?? 0;
  }

  /**
   * Reserve `qty` units. Resolves to true if reserved, false if not enough stock.
   */
  async reserve(sku: string, qty: number): Promise<boolean> {
    if (!Number.isInteger(qty) || qty <= 0) throw new Error("qty must be a positive integer");
    const current = this.available(sku);
    if (current < qty) return false;
    await this.writer.write(sku, current - qty);
    this.stock.set(sku, current - qty);
    return true;
  }

  /** Give units back, e.g. after a failed checkout. */
  async release(sku: string, qty: number): Promise<void> {
    const current = this.available(sku);
    await this.writer.write(sku, current + qty);
    this.stock.set(sku, current + qty);
  }
}
