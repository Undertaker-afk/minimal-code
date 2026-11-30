import { createDeps } from "../../src/server";
import { createPlatform } from "../../src/platform/platform";
import { ManualClock } from "../../src/util/clock";
import { Router } from "../../src/http/router";
import type { Principal } from "../../src/http/context";
import { createPaymentsModule } from "../../src/payments";

export const VISA = { number: "4242 4242 4242 4242", expMonth: 12, expYear: 2030, cvc: "123", name: "Ada" };
export const staff: Principal = { userId: "u1", email: "s@shop.test", role: "staff", sessionId: "s1" };
export const customer: Principal = { userId: "u2", email: "c@shop.test", role: "customer", customerId: "cus_1", sessionId: "s2" };

export function setup(due: Record<string, number> = { ord_1: 5000, ord_2: 1234 }) {
  const deps = createDeps();
  const clock = new ManualClock("2026-03-10T10:00:00Z");
  const p = createPlatform(deps, { clock });
  const events: { name: string; payload: unknown }[] = [];
  for (const name of ["payment.succeeded", "payment.failed", "payment.refunded"] as const)
    p.bus.on(name, (payload) => void events.push({ name, payload }));
  const mod = createPaymentsModule(p, { amountDue: (id) => due[id] });
  const router = new Router();
  mod.register(router);
  const call = (method: string, path: string, body?: unknown, opts: { principal?: Principal; headers?: Record<string, string>; raw?: string } = {}) => {
    const url = new URL(`http://x${path}`);
    const payload = opts.raw ?? (body === undefined ? undefined : JSON.stringify(body));
    const req = new Request(url, { method, body: payload, headers: opts.headers });
    return router.handle({ req, url, query: url.searchParams, deps, requestId: "t", principal: opts.principal }) as Promise<Response>;
  };
  return { p, clock, events, payments: mod.payments, call };
}
