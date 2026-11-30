import { Cart } from "./cart";
import { Catalog } from "./catalog";
import { handleExtensions } from "./http/extensions";
import { Inventory } from "./inventory";
import { OrderService } from "./orders";

export interface AppDeps {
  catalog: Catalog;
  inventory: Inventory;
  orders: OrderService;
}

export function createDeps(): AppDeps {
  const catalog = new Catalog();
  const inventory = new Inventory();
  return { catalog, inventory, orders: new OrderService(inventory) };
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

/** Returns a fetch handler. Use with Bun.serve({ fetch }) or call it directly in tests. */
export function createServer(deps: AppDeps = createDeps()): (req: Request) => Promise<Response> {
  const carts = new Map<string, Cart>();

  return async (req: Request): Promise<Response> => {
    const url = new URL(req.url);
    const parts = url.pathname.split("/").filter(Boolean);
    try {
      if (req.method === "GET" && url.pathname === "/health") return json({ ok: true });

      if (parts[0] === "products") {
        if (req.method === "GET" && parts.length === 1) return json(deps.catalog.all());
        if (req.method === "GET" && parts.length === 2) {
          const p = deps.catalog.get(parts[1]);
          return p ? json(p) : json({ error: "not found" }, 404);
        }
      }

      if (parts[0] === "carts") {
        if (req.method === "POST" && parts.length === 1) {
          const cart = new Cart(deps.catalog);
          carts.set(cart.id, cart);
          return json({ id: cart.id }, 201);
        }
        const cart = parts[1] ? carts.get(parts[1]) : undefined;
        if (!cart) return json({ error: "cart not found" }, 404);
        if (req.method === "GET" && parts.length === 2) {
          return json({ id: cart.id, items: cart.items(), totals: cart.calcualteTotals() });
        }
        if (req.method === "POST" && parts[2] === "items") {
          const body = (await req.json()) as { sku?: string; qty?: number };
          if (!body.sku) return json({ error: "sku required" }, 400);
          cart.addItem(body.sku, body.qty ?? 1);
          return json({ id: cart.id, items: cart.items(), totals: cart.calcualteTotals() });
        }
        if (req.method === "POST" && parts[2] === "checkout") {
          const order = await deps.orders.checkout(cart);
          carts.delete(cart.id);
          return json(order, 201);
        }
      }

      if (parts[0] === "orders" && req.method === "GET" && parts.length === 2) {
        const o = deps.orders.get(parts[1]);
        return o ? json(o) : json({ error: "not found" }, 404);
      }

      const ext = await handleExtensions(req, url, deps);
      if (ext) return ext;

      return json({ error: "not found" }, 404);
    } catch (err) {
      // TODO: map domain errors to proper status codes
      return json({ error: String((err as Error).message ?? err) }, 500);
    }
  };
}
