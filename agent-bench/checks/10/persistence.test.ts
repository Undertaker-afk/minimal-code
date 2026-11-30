import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseProducts } from "../../src/csv";
import { SEED_CSV } from "../../src/seed";
import { openApp } from "../../src/app";
import { FileStore, MemoryStore } from "../../src/store";

const dirs: string[] = [];
function tmp() { const d = mkdtempSync(join(tmpdir(), "shopkeep-")); dirs.push(d); return d; }
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

async function boot(dataFile?: string, seedStock = true) {
  const app = await openApp(dataFile ? { dataFile } : {});
  for (const p of parseProducts(SEED_CSV)) {
    app.deps.catalog.add(p);
    if (seedStock) await app.deps.inventory.setStock(p.sku, 10);
  }
  const call = async (method: string, path: string, body?: unknown, headers: Record<string, string> = {}) => {
    const r = await app.handle(new Request(`http://test${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) }));
    return { status: r.status, body: (await r.json()) as any };
  };
  return { app, call };
}

async function buy(call: any, sku: string, qty: number, headers: Record<string, string> = {}) {
  const { body: { id } } = await call("POST", "/carts");
  await call("POST", `/carts/${id}/items`, { sku, qty });
  return { cartId: id, res: await call("POST", `/carts/${id}/checkout`, undefined, headers) };
}

test("stores roundtrip", async () => {
  for (const store of [new MemoryStore(), new FileStore(join(tmp(), "s.json"))]) {
    await store.put("things", "a", { n: 1 });
    await store.put("things", "b", { n: 2 });
    await store.put("things", "a", { n: 3 });
    expect(await store.get("things", "a")).toEqual({ n: 3 });
    expect(await store.get("things", "zzz")).toBeUndefined();
    expect(((await store.list("things")) as any[]).map((x) => x.n).sort()).toEqual([2, 3]);
    expect(await store.list("empty")).toEqual([]);
  }
});

test("FileStore survives reopen, concurrent puts are not lost, file stays valid JSON", async () => {
  const d = tmp();
  const file = join(d, "s.json");
  const s1 = new FileStore(file);
  await Promise.all(Array.from({ length: 25 }, (_, i) => s1.put("c", `k${i}`, i)));
  JSON.parse(readFileSync(file, "utf8"));
  const s2 = new FileStore(file);
  expect(((await s2.list("c")) as number[]).sort((a, b) => a - b)).toEqual(Array.from({ length: 25 }, (_, i) => i));
  expect(readdirSync(d)).toEqual(["s.json"]);
});

test("orders and stock survive a restart; ids do not collide", async () => {
  const file = join(tmp(), "data.json");
  const a = await boot(file);
  const { res } = await buy(a.call, "TEA-001", 3);
  expect(res.status).toBe(201);
  await a.app.close();

  const b = await boot(file, false);
  expect(b.app.deps.inventory.available("TEA-001")).toBe(7);
  expect((await b.call("GET", `/orders/${res.body.id}`)).body).toEqual(res.body);
  const second = await buy(b.call, "TEA-001", 1);
  expect(second.res.status).toBe(201);
  expect(second.res.body.id).not.toBe(res.body.id);
  expect(b.app.deps.inventory.available("TEA-001")).toBe(6);
  await b.app.close();
});

test("Idempotency-Key makes checkout safe to retry, also across restarts", async () => {
  const file = join(tmp(), "data.json");
  const a = await boot(file);
  const h = { "Idempotency-Key": "abc-123" };
  const first = await buy(a.call, "MUG-001", 2, h);
  expect(first.res.status).toBe(201);
  const retry = await a.call("POST", `/carts/${first.cartId}/checkout`, undefined, h);
  expect([200, 201]).toContain(retry.status);
  expect(retry.body).toEqual(first.res.body);
  expect(a.app.deps.inventory.available("MUG-001")).toBe(8);
  const noKey = await a.call("POST", `/carts/${first.cartId}/checkout`);
  expect(noKey.status).toBe(404);
  await a.app.close();

  const b = await boot(file, false);
  const again = await b.call("POST", `/carts/${first.cartId}/checkout`, undefined, h);
  expect(again.body).toEqual(first.res.body);
  expect(b.app.deps.inventory.available("MUG-001")).toBe(8);
  await b.app.close();
});

test("concurrent checkouts with the same key create one order", async () => {
  const a = await boot(undefined);
  const { body: { id } } = await a.call("POST", "/carts");
  await a.call("POST", `/carts/${id}/items`, { sku: "KET-001", qty: 1 });
  const h = { "Idempotency-Key": "same" };
  const rs = await Promise.all([1, 2, 3].map(() => a.call("POST", `/carts/${id}/checkout`, undefined, h)));
  expect(new Set(rs.map((r) => r.body.id)).size).toBe(1);
  expect(a.app.deps.inventory.available("KET-001")).toBe(9);
  await a.app.close();
});

test("memory mode works without a data file", async () => {
  const a = await boot(undefined);
  expect((await buy(a.call, "CHO-001", 1)).res.status).toBe(201);
  await a.app.close();
});
