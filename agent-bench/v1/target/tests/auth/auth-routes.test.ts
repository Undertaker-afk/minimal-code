import { expect, test } from "bun:test";
import { setup } from "./helpers";

test("register creates customer + user and returns a working token", async () => {
  const t = setup();
  const res = await t.call("POST", "/api/auth/register", { body: { email: " Ada@Example.com ", password: "correct horse", name: "Ada" } });
  expect(res.status).toBe(201);
  expect(res.body.user).toEqual({ id: "usr_1", email: "ada@example.com", role: "customer", customerId: "cus_1", name: "Ada" });
  const me = await t.call("GET", "/api/auth/me", { token: res.body.token });
  expect(me.status).toBe(200);
  expect(me.body.user.email).toBe("ada@example.com");
  expect(me.body.permissions).toContain("account:manage");
  expect(t.events.map((e) => e.name)).toContain("customer.registered");
});

test("register rejects short passwords and duplicate emails", async () => {
  const t = setup();
  const short = await t.call("POST", "/api/auth/register", { body: { email: "a@b.de", password: "short", name: "A" } });
  expect(short.status).toBe(400);
  expect(short.body.issues[0].path).toBe("password");
  expect(t.customers.list()).toHaveLength(0);
  await t.registerUser();
  const dup = await t.call("POST", "/api/auth/register", { body: { email: "ADA@example.com", password: "another pass", name: "B" } });
  expect(dup.status).toBe(409);
});

test("register links an existing customer without login", async () => {
  const t = setup();
  const existing = t.customers.create({ email: "imported@example.com", name: "Imported" });
  const { user } = await t.registerUser("imported@example.com", "long enough", "Other Name");
  expect(user.customerId).toBe(existing.id);
  expect(user.name).toBe("Imported");
});

test("login succeeds with correct credentials and emits auth.login", async () => {
  const t = setup();
  await t.registerUser();
  const res = await t.call("POST", "/api/auth/login", { body: { email: "ada@example.com", password: "correct horse" } });
  expect(res.status).toBe(200);
  expect(res.body.token).toBeString();
  expect(t.events.some((e) => e.name === "auth.login")).toBe(true);
});

test("login with wrong password or unknown email is 401", async () => {
  const t = setup();
  await t.registerUser();
  expect((await t.call("POST", "/api/auth/login", { body: { email: "ada@example.com", password: "wrong pass" } })).status).toBe(401);
  expect((await t.call("POST", "/api/auth/login", { body: { email: "nobody@example.com", password: "whatever1" } })).status).toBe(401);
  expect(t.events.filter((e) => e.name === "auth.login_failed")).toHaveLength(2);
});

test("login is rate limited after 5 failures per email+ip within 15 minutes", async () => {
  const t = setup();
  await t.registerUser();
  const attempt = (password: string, ip = "1.2.3.4") => t.call("POST", "/api/auth/login", { body: { email: "ada@example.com", password }, ip });
  for (let i = 0; i < 5; i++) expect((await attempt("wrong pass")).status).toBe(401);
  expect((await attempt("correct horse")).status).toBe(429);
  expect((await attempt("correct horse", "5.6.7.8")).status).toBe(200);
  t.clock.advance(15 * 60_000 + 1);
  expect((await attempt("correct horse")).status).toBe(200);
});

test("logout revokes the session", async () => {
  const t = setup();
  const { token } = await t.registerUser();
  expect((await t.call("POST", "/api/auth/logout", { token })).status).toBe(204);
  expect((await t.call("GET", "/api/auth/me", { token })).status).toBe(401);
});

test("me without or with garbage token is 401", async () => {
  const t = setup();
  expect((await t.call("GET", "/api/auth/me")).status).toBe(401);
  expect((await t.call("GET", "/api/auth/me", { token: "not-a-session" })).status).toBe(401);
});

test("sessions slide: activity keeps them alive, 7 idle days expire them", async () => {
  const t = setup();
  const { token } = await t.registerUser();
  t.clock.advance(6 * 86_400_000);
  expect((await t.call("GET", "/api/auth/me", { token })).status).toBe(200);
  t.clock.advance(6 * 86_400_000);
  expect((await t.call("GET", "/api/auth/me", { token })).status).toBe(200);
  t.clock.advance(7 * 86_400_000);
  expect((await t.call("GET", "/api/auth/me", { token })).status).toBe(401);
});

test("ensureAdmin creates an admin once", async () => {
  const t = setup();
  const a = await t.auth.users.ensureAdmin("admin@shop.test", "admin-password");
  const b = await t.auth.users.ensureAdmin("admin@shop.test", "other-password");
  expect(a.id).toBe(b.id);
  expect(a.role).toBe("admin");
  const res = await t.call("POST", "/api/auth/login", { body: { email: "admin@shop.test", password: "admin-password" } });
  expect(res.body.user).toEqual({ id: a.id, email: "admin@shop.test", role: "admin", name: "admin" });
});
