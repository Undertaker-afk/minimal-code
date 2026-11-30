import type { CustomerPort } from "../import/customer-import";
import type { Cents } from "../money";
import type { Order } from "../orders";
import type { Platform } from "../platform/platform";
import { writeCsv } from "./csv-writer";
import { writeNdjson } from "./ndjson";

/** A core order, optionally enriched with fulfilment data by the integrator. */
export interface OrderExportRow extends Order {
  status?: string;
  email?: string;
  country?: string;
  grandTotal?: Cents;
}

export interface Exporters {
  productsCsv(): string;
  customersNdjson(): string;
  ordersNdjson(): string;
  ordersCsv(): string;
}

/** Cents as a plain decimal euro amount ("4.50"), the format the product import reads. */
export const euros = (cents: Cents): string => (cents / 100).toFixed(2);

export function createExporters(p: Platform, ports: { customers: CustomerPort; orders: () => OrderExportRow[] }): Exporters {
  return {
    productsCsv: () =>
      writeCsv(
        [
          { header: "sku", value: (x) => x.sku },
          { header: "name", value: (x) => x.name },
          { header: "category", value: (x) => x.category },
          { header: "price", value: (x) => euros(x.price) },
          { header: "tags", value: (x) => x.tags.join("|") },
          { header: "stock", value: (x) => p.deps.inventory.available(x.sku) },
        ],
        p.deps.catalog.all(),
      ),
    customersNdjson: () => writeNdjson(ports.customers.list()),
    ordersNdjson: () => writeNdjson(ports.orders()),
    ordersCsv: () =>
      writeCsv<OrderExportRow>(
        [
          { header: "id", value: (o) => o.id },
          { header: "createdAt", value: (o) => o.createdAt },
          { header: "status", value: (o) => o.status },
          { header: "email", value: (o) => o.email },
          { header: "country", value: (o) => o.country },
          { header: "items", value: (o) => o.lines.reduce((n, l) => n + l.qty, 0) },
          { header: "subtotal", value: (o) => euros(o.totals.subtotal) },
          { header: "discount", value: (o) => euros(o.totals.discount) },
          { header: "total", value: (o) => euros(o.totals.total) },
          { header: "grandTotal", value: (o) => (o.grandTotal === undefined ? undefined : euros(o.grandTotal)) },
        ],
        ports.orders(),
      ),
  };
}
