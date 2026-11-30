import type { Cart, CartTotals } from "./cart";
import type { CartLine } from "./discounts";
import type { Inventory } from "./inventory";

export interface Order {
  id: string;
  cartId: string;
  lines: CartLine[];
  totals: CartTotals;
  createdAt: string;
}

let nextOrderId = 1;

export class OrderService {
  private orders = new Map<string, Order>();

  constructor(private readonly inventory: Inventory, private readonly now: () => Date = () => new Date()) {}

  async checkout(cart: Cart): Promise<Order> {
    if (cart.isEmpty()) throw new Error("cart is empty");
    const lines = cart.items();
    const reserved: CartLine[] = [];
    for (const line of lines) {
      const ok = await this.inventory.reserve(line.sku, line.qty);
      if (!ok) {
        for (const r of reserved) await this.inventory.release(r.sku, r.qty);
        throw new Error(`out of stock: ${line.sku}`);
      }
      reserved.push(line);
    }
    const order: Order = {
      id: `o${nextOrderId++}`,
      cartId: cart.id,
      lines,
      totals: cart.calcualteTotals(),
      createdAt: this.now().toISOString(),
    };
    this.orders.set(order.id, order);
    return order;
  }

  get(id: string): Order | undefined {
    return this.orders.get(id);
  }

  all(): Order[] {
    return [...this.orders.values()];
  }
}
