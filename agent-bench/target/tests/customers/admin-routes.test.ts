import { expect, test } from "bun:test";
import type { Principal } from "../../src/http/context";
import { setup } from "../auth/helpers";

const staff: Principal = { userId: "usr_s", email: "staff@shop.test", role: "staff", sessionId: "ses_s" };

function seeded() {
  const t = setup({
    orderStats: (id) =>
      id === "cus_2" ? { count: 4, total: 80_000, lastOrderAt: "2026-02-20T00:00:00Z" }
      : id === "cus_3" ? { count: 3, total: 9_000, lastOrderAt: "2025-06-01T00:00:00Z" }
      : { count: 0, total: 0 },
  });
  t.customers.create({ email: "anna@example.com", name: "Anna Müller" });
  t.customers.create({ email: "ben@example.com", name: "Ben Ötzi" });
  t.customers.create({ email: "cara@example.com", name: "Cara" });
  return t;
}

test("admin customer list requires staff", async () => {
  const t = seeded();
  expect((await t.call("GET", "/api/admin/customers")).status).toBe(401);
  const customer: Principal = { ...staff, role: "customer", customerId: "cus_1" };
  expect((await t.call("GET", "/api/admin/customers", { principal: customer })).status).toBe(403);
});

test("admin list paginates and attaches segments", async () => {
  const t = seeded();
  const res = await t.call("GET", "/api/admin/customers?limit=2", { principal: staff });
  expect(res.body).toMatchObject({ total: 3, limit: 2, offset: 0 });
  expect(res.body.items.map((c: { segment: string }) => c.segment)).toEqual(["new", "vip"]);
});

test("admin list filters by folded query and segment", async () => {
  const t = seeded();
  const byName = await t.call("GET", "/api/admin/customers?q=otzi", { principal: staff });
  expect(byName.body.items.map((c: { id: string }) => c.id)).toEqual(["cus_2"]);
  const dormant = await t.call("GET", "/api/admin/customers?segment=dormant", { principal: staff });
  expect(dormant.body.items.map((c: { id: string }) => c.id)).toEqual(["cus_3"]);
  expect((await t.call("GET", "/api/admin/customers?segment=gold", { principal: staff })).status).toBe(400);
});

test("admin customer detail includes stats and 404s for unknown ids", async () => {
  const t = seeded();
  const res = await t.call("GET", "/api/admin/customers/cus_2", { principal: staff });
  expect(res.body).toMatchObject({ id: "cus_2", segment: "vip", stats: { count: 4 }, addresses: [] });
  expect((await t.call("GET", "/api/admin/customers/cus_99", { principal: staff })).status).toBe(404);
});

test("customer service rejects duplicate emails and invalid phone on create", () => {
  const t = seeded();
  expect(() => t.customers.create({ email: "ANNA@example.com", name: "Dup" })).toThrow("already exists");
  expect(() => t.customers.create({ email: "x@example.com", name: "X", phone: "nope" })).toThrow("phone");
  expect(t.customers.findByEmail("Anna@Example.com")?.id).toBe("cus_1");
});
