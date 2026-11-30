import { expect, test } from "bun:test";
import { setup } from "../auth/helpers";

const address = { name: "Ada Lovelace", line1: "Unter den Linden 1", city: "Berlin", postalCode: "10117", country: "DE" };

test("account requires sign-in", async () => {
  const t = setup();
  expect((await t.call("GET", "/api/account")).status).toBe(401);
});

test("get and patch own account", async () => {
  const t = setup();
  const { token } = await t.registerUser();
  const got = await t.call("GET", "/api/account", { token });
  expect(got.body).toMatchObject({ id: "cus_1", email: "ada@example.com", marketingOptIn: false, segment: "new" });
  const patched = await t.call("PATCH", "/api/account", { token, body: { phone: "0170 1234567", marketingOptIn: true } });
  expect(patched.status).toBe(200);
  expect(patched.body).toMatchObject({ phone: "+491701234567", marketingOptIn: true });
  expect(t.events.some((e) => e.name === "customer.updated")).toBe(true);
  const bad = await t.call("PATCH", "/api/account", { token, body: { phone: "abc" } });
  expect(bad.status).toBe(400);
});

test("address CRUD", async () => {
  const t = setup();
  const { token } = await t.registerUser();
  const created = await t.call("POST", "/api/account/addresses", { token, body: address });
  expect(created.status).toBe(201);
  expect(created.body).toMatchObject({ id: "adr_1", isDefault: true, country: "DE" });
  const updated = await t.call("PUT", "/api/account/addresses/adr_1", { token, body: { ...address, city: "Potsdam", postalCode: "14467" } });
  expect(updated.body.city).toBe("Potsdam");
  expect((await t.call("GET", "/api/account/addresses", { token })).body).toHaveLength(1);
  expect((await t.call("DELETE", "/api/account/addresses/adr_1", { token })).status).toBe(204);
  expect((await t.call("DELETE", "/api/account/addresses/adr_1", { token })).status).toBe(404);
});

test("address validation reports the postal code field", async () => {
  const t = setup();
  const { token } = await t.registerUser();
  const res = await t.call("POST", "/api/account/addresses", { token, body: { ...address, postalCode: "ABC" } });
  expect(res.status).toBe(400);
  expect(res.body.issues).toEqual([{ path: "postalCode", message: "is not valid for the country" }]);
  const missing = await t.call("POST", "/api/account/addresses", { token, body: { city: "Berlin" } });
  expect(missing.body.issues.map((i: { path: string }) => i.path)).toEqual(["name", "line1", "postalCode", "country"]);
});

test("staff without customer profile gets 403 on /api/account", async () => {
  const t = setup();
  const res = await t.call("GET", "/api/account", { principal: { userId: "usr_9", email: "s@shop.test", role: "staff", sessionId: "ses_9" } });
  expect(res.status).toBe(403);
});

test("GDPR export includes addresses and port extras", async () => {
  const t = setup({ exportExtras: (id) => ({ orders: [{ id: "ord_1", customerId: id }] }) });
  const { token } = await t.registerUser();
  await t.call("POST", "/api/account/addresses", { token, body: address });
  const res = await t.call("GET", "/api/account/export", { token });
  expect(res.status).toBe(200);
  expect(res.body.customer.email).toBe("ada@example.com");
  expect(res.body.addresses).toHaveLength(1);
  expect(res.body.orders).toEqual([{ id: "ord_1", customerId: "cus_1" }]);
  expect(res.body.exportedAt).toBe("2026-03-02T10:00:00.000Z");
});

test("erasing the account anonymizes data and removes login + sessions", async () => {
  const t = setup();
  const { token } = await t.registerUser();
  await t.call("POST", "/api/account/addresses", { token, body: address });
  expect((await t.call("DELETE", "/api/account", { token })).status).toBe(204);
  const stored = t.customers.get("cus_1")!;
  expect(stored.email).not.toContain("ada");
  expect(stored.name).toBe("Erased customer");
  expect(stored.erasedAt).toBeDefined();
  expect(t.customers.addresses.list("cus_1")).toEqual([]);
  expect(t.customers.findByEmail("ada@example.com")).toBeUndefined();
  expect(t.auth.users.findByEmail("ada@example.com")).toBeUndefined();
  expect((await t.call("GET", "/api/auth/me", { token })).status).toBe(401);
  expect(t.events.find((e) => e.name === "customer.erased")?.payload).toEqual({ customerId: "cus_1", email: "ada@example.com", at: "2026-03-02T10:00:00.000Z" });
  // the email can be used again afterwards
  expect((await t.call("POST", "/api/auth/register", { body: { email: "ada@example.com", password: "fresh start", name: "Ada" } })).status).toBe(201);
});
