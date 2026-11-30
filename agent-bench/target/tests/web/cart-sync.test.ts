import { describe, expect, test } from "bun:test";
import { createApi } from "../../src/web/client/core/api";
import { memoryStorage } from "../../src/web/client/core/storage";
import { CartSync, PROMO_UNAVAILABLE } from "../../src/web/client/services/cart-sync";
import { fakeShop } from "./fake-shop";

function setup(opts: { discounts?: boolean } = {}) {
  const shop = fakeShop(opts);
  const storage = memoryStorage();
  const api = createApi({ fetch: shop.fetch, baseUrl: "http://shop.test" });
  return { shop, storage, api, cart: new CartSync(api, storage) };
}

describe("CartSync", () => {
  test("first add creates a server cart and persists lines", async () => {
    const { cart, storage, shop } = setup();
    const server = await cart.add("TEA-001", 2);
    expect(server.totals.subtotal).toBe(900);
    expect(cart.state.lines).toEqual([{ sku: "TEA-001", qty: 2 }]);
    expect(JSON.parse(storage.getItem("shopkeep.cart.v1")!).cartId).toBe(server.id);
    expect(shop.calls).toEqual(["POST /carts", "POST /carts/c1/items"]);
  });

  test("subsequent adds reuse the cart and accumulate quantity", async () => {
    const { cart } = setup();
    await cart.add("TEA-001");
    const server = await cart.add("TEA-001", 2);
    expect(server.id).toBe("c1");
    expect(cart.qtyOf("TEA-001")).toBe(3);
    expect(cart.count()).toBe(3);
  });

  test("recreates the cart when the server forgot it (404)", async () => {
    const { cart, shop } = setup();
    await cart.add("TEA-001");
    shop.forget("c1");
    const server = await cart.add("MUG-001");
    expect(server.id).toBe("c2");
    expect(server.items.map((l) => [l.sku, l.qty])).toEqual([["TEA-001", 1], ["MUG-001", 1]]);
  });

  test("decreasing quantity rebuilds a fresh cart with re-applied codes", async () => {
    const { cart } = setup();
    await cart.add("TEA-001", 3);
    await cart.add("MUG-001");
    expect((await cart.applyCode("SAVE10")).ok).toBe(true);
    const server = (await cart.setQty("TEA-001", 1))!;
    expect(server.id).not.toBe("c1");
    expect(server.items.find((l) => l.sku === "TEA-001")!.qty).toBe(1);
    expect(server.totals.discount).toBe(Math.round((450 + 1200) * 0.1));
    expect(cart.couponCodes()).toEqual(["SAVE10"]);
  });

  test("removing the last line empties local state without a server cart", async () => {
    const { cart } = setup();
    await cart.add("TEA-001");
    expect(await cart.remove("TEA-001")).toBeUndefined();
    expect(cart.state.cartId).toBeUndefined();
    expect(cart.count()).toBe(0);
  });

  test("rebuild drops lines the server rejects", async () => {
    const { storage, api } = setup();
    storage.setItem("shopkeep.cart.v1", JSON.stringify({ lines: [{ sku: "TEA-001", qty: 1 }, { sku: "GONE-1", qty: 2 }], codes: [] }));
    const cart = new CartSync(api, storage);
    const server = await cart.load();
    expect(server!.items.map((l) => l.sku)).toEqual(["TEA-001"]);
    expect(cart.state.lines).toEqual([{ sku: "TEA-001", qty: 1 }]);
  });

  test("failed add leaves local lines untouched", async () => {
    const { cart } = setup();
    await cart.add("TEA-001");
    await expect(cart.add("NOPE")).rejects.toThrow("unknown product: NOPE");
    expect(cart.state.lines).toEqual([{ sku: "TEA-001", qty: 1 }]);
  });
});

describe("promo codes", () => {
  test("unknown code shows the server message", async () => {
    const { cart } = setup();
    await cart.add("TEA-001");
    expect(await cart.applyCode("BOGUS")).toEqual({ ok: false, message: "Unknown or expired code" });
  });

  test("discounts endpoint missing (404 with a live cart) is reported as unavailable", async () => {
    const { cart } = setup({ discounts: false });
    await cart.add("TEA-001");
    const res = await cart.applyCode("SAVE10");
    expect(res).toEqual({ ok: false, message: PROMO_UNAVAILABLE, unavailable: true });
    expect(cart.couponCodes()).toEqual([]);
  });

  test("an expired cart is rebuilt before applying the discount", async () => {
    const { cart, shop } = setup();
    await cart.add("TEA-001");
    shop.forget("c1");
    expect((await cart.applyCode("SAVE10")).ok).toBe(true);
    const server = await cart.load();
    expect(server!.totals.discount).toBe(45);
  });

  test("free-shipping codes are stored without touching the cart", async () => {
    const { cart, shop } = setup();
    await cart.add("TEA-001");
    const before = shop.calls.length;
    const res = await cart.applyCode(" SHIPFREE ");
    expect(res.ok && res.applied.freeShipping).toBe(true);
    expect(shop.calls.slice(before)).toEqual(["GET /api/promotions/codes/SHIPFREE"]);
    expect(cart.couponCodes()).toEqual(["SHIPFREE"]);
  });

  test("applying the same code twice is rejected locally", async () => {
    const { cart } = setup();
    await cart.add("TEA-001");
    await cart.applyCode("SAVE10");
    expect(await cart.applyCode("save10")).toEqual({ ok: false, message: "That code is already applied." });
  });

  test("clear() forgets lines, codes and the cart id", async () => {
    const { cart } = setup();
    await cart.add("TEA-001");
    await cart.applyCode("SHIPFREE");
    cart.clear();
    expect(cart.state).toEqual({ cartId: undefined, lines: [], codes: [] });
  });
});
