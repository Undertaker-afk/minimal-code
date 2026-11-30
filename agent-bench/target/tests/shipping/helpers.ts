import { parseProducts } from "../../src/csv";
import { Router } from "../../src/http/router";
import type { Principal } from "../../src/http/context";
import { createPlatform, type Platform } from "../../src/platform/platform";
import { SEED_CSV } from "../../src/seed";
import { createDeps } from "../../src/server";
import { ManualClock } from "../../src/util/clock";

/** A platform with the seed catalog, stock 20 per sku and a manual clock (Mon 2026-01-05 09:00 UTC). */
export function seededPlatform(at = "2026-01-05T09:00:00Z"): Platform & { clock: ManualClock } {
  const deps = createDeps();
  for (const p of parseProducts(SEED_CSV)) {
    deps.catalog.add(p);
    deps.inventory.setStock(p.sku, 20);
  }
  const clock = new ManualClock(at);
  return createPlatform(deps, { clock }) as Platform & { clock: ManualClock };
}

export function caller(router: Router, p: Platform) {
  return async (method: string, path: string, body?: unknown, principal?: Principal) => {
    const url = new URL(`http://test${path}`);
    const req = new Request(url, { method, body: body === undefined ? undefined : JSON.stringify(body) });
    const res = await router.handle({ req, url, query: url.searchParams, deps: p.deps, requestId: "t", principal });
    if (!res) throw new Error(`no route for ${method} ${path}`);
    return { status: res.status, body: res.status === 204 ? null : await res.json() };
  };
}
