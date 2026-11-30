import { cheapHasher } from "../../src/auth/password";
import { createAuthModule } from "../../src/auth";
import { createCustomersModule, type CustomersPorts } from "../../src/customers";
import type { Principal } from "../../src/http/context";
import { Router } from "../../src/http/router";
import { createPlatform } from "../../src/platform/platform";
import type { ShopEvents } from "../../src/platform/events";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";

export function setup(ports: CustomersPorts = {}) {
  const clock = new ManualClock("2026-03-02T10:00:00Z");
  const p = createPlatform(createDeps(), { clock });
  const customersModule = createCustomersModule(p, ports);
  const auth = createAuthModule(p, { customers: customersModule.customers }, { hasher: cheapHasher });
  const router = new Router().use(auth.middleware);
  auth.register(router);
  customersModule.register(router);
  const events: { name: keyof ShopEvents; payload: unknown }[] = [];
  for (const name of ["customer.registered", "customer.updated", "customer.erased", "auth.login", "auth.login_failed"] as const) {
    p.bus.on(name, (payload) => void events.push({ name, payload }));
  }

  async function call(method: string, path: string, opts: { body?: unknown; token?: string; ip?: string; principal?: Principal } = {}) {
    const headers: Record<string, string> = {};
    if (opts.token) headers.authorization = `Bearer ${opts.token}`;
    if (opts.ip) headers["x-forwarded-for"] = opts.ip;
    const url = new URL(`http://test${path}`);
    const req = new Request(url, { method, headers, body: opts.body === undefined ? undefined : JSON.stringify(opts.body) });
    const res = await router.handle({ req, url, query: url.searchParams, deps: p.deps, requestId: "t", principal: opts.principal });
    if (!res) throw new Error(`no route for ${method} ${path}`);
    const text = await res.text();
    return { status: res.status, body: text ? JSON.parse(text) : undefined };
  }

  async function registerUser(email = "ada@example.com", password = "correct horse", name = "Ada Lovelace") {
    const res = await call("POST", "/api/auth/register", { body: { email, password, name } });
    return res.body as { token: string; user: { id: string; customerId: string; email: string; role: string; name: string } };
  }

  return { p, clock, customers: customersModule.customers, auth, router, events, call, registerUser };
}
