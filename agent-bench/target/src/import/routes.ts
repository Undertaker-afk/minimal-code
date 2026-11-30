import { readText } from "../http/body";
import { requireRole } from "../http/guards";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { importCustomers, type CustomerPort } from "./customer-import";
import { importProducts } from "./product-import";

const IMPORT_LIMIT = 2 * 1024 * 1024;
const isDryRun = (q: URLSearchParams) => ["1", "true"].includes(q.get("dryRun") ?? "");

export function registerImportRoutes(router: Router, p: Platform, customers: CustomerPort): void {
  router.post("/api/admin/import/products", async (ctx) => {
    const actor = requireRole(ctx, "staff");
    const csv = await readText(ctx.req, IMPORT_LIMIT);
    return json(await importProducts(p, csv, { dryRun: isDryRun(ctx.query), actor: actor.email }));
  });

  router.post("/api/admin/import/customers", async (ctx) => {
    requireRole(ctx, "staff");
    const csv = await readText(ctx.req, IMPORT_LIMIT);
    return json(importCustomers(customers, csv, { dryRun: isDryRun(ctx.query) }));
  });
}
