import { createExporters, type Exporters, type OrderExportRow } from "../export/exporters";
import { registerExportRoutes } from "../export/routes";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { CustomerPort } from "./customer-import";
import { importCustomers } from "./customer-import";
import { importProducts } from "./product-import";
import type { ImportReport } from "./report";
import { registerImportRoutes } from "./routes";

export type { CustomerPort, CustomerRow } from "./customer-import";
export type { OrderExportRow } from "../export/exporters";
export type { ImportReport, ImportIssue } from "./report";

export interface ImportExportPorts {
  customers: CustomerPort;
  /** Orders joined with fulfilment data; defaults to the bare core orders. */
  orders?: () => OrderExportRow[];
}

export interface ImportExportModule {
  importProducts(csv: string, opts?: { dryRun?: boolean; actor?: string }): Promise<ImportReport>;
  importCustomers(csv: string, opts?: { dryRun?: boolean }): ImportReport;
  exporters: Exporters;
  register(router: Router): void;
}

export function createImportExportModule(p: Platform, ports: ImportExportPorts): ImportExportModule {
  const orders = ports.orders ?? (() => p.deps.orders.all());
  const exporters = createExporters(p, { customers: ports.customers, orders });
  return {
    importProducts: (csv, opts = {}) => importProducts(p, csv, { dryRun: opts.dryRun ?? false, actor: opts.actor ?? "system" }),
    importCustomers: (csv, opts = {}) => importCustomers(ports.customers, csv, { dryRun: opts.dryRun ?? false }),
    exporters,
    register(router) {
      registerImportRoutes(router, p, ports.customers);
      registerExportRoutes(router, exporters);
    },
  };
}
