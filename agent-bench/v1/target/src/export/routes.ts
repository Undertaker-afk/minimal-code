import { requireRole } from "../http/guards";
import { csvResponse, ndjsonResponse } from "../http/respond";
import type { Router } from "../http/router";
import type { Exporters } from "./exporters";

export function registerExportRoutes(router: Router, exporters: Exporters): void {
  router.get("/api/admin/export/products.csv", (ctx) => {
    requireRole(ctx, "staff");
    return csvResponse(exporters.productsCsv(), "products.csv");
  });
  router.get("/api/admin/export/customers.ndjson", (ctx) => {
    requireRole(ctx, "staff");
    return ndjsonResponse(exporters.customersNdjson());
  });
  router.get("/api/admin/export/orders.ndjson", (ctx) => {
    requireRole(ctx, "staff");
    return ndjsonResponse(exporters.ordersNdjson());
  });
  router.get("/api/admin/export/orders.csv", (ctx) => {
    requireRole(ctx, "staff");
    return csvResponse(exporters.ordersCsv(), "orders.csv");
  });
}
