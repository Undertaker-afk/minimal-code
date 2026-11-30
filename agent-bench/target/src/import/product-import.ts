import type { Product } from "../csv";
import type { Platform } from "../platform/platform";
import { readCsvTable } from "./csv-reader";
import { emptyReport, RowCheck, type ImportReport } from "./report";

const SKU = /^[A-Za-z0-9][A-Za-z0-9-]{1,31}$/;
const PRICE = /^\d{1,7}([.,]\d{1,2})?$/;

interface ParsedRow {
  product: Product;
  stock?: number;
}

function parseRow(values: Record<string, string>, check: RowCheck): ParsedRow | undefined {
  const { sku, name, category, price, tags = "", stock = "" } = values;
  if (!SKU.test(sku)) check.fail("sku", "must be 2-32 letters, digits or dashes");
  if (!name) check.fail("name", "is required");
  else if (name.length > 120) check.fail("name", "must have at most 120 characters");
  if (!category) check.fail("category", "is required");
  if (!PRICE.test(price)) check.fail("price", `invalid price "${price}" (euros, e.g. 4.50)`);
  const qty = stock === "" ? undefined : Number(stock);
  if (qty !== undefined && (!Number.isInteger(qty) || qty < 0)) check.fail("stock", "must be a non-negative integer");
  if (!check.ok) return undefined;
  const [euros, frac = ""] = price.split(/[.,]/);
  return {
    product: {
      sku,
      name,
      category: category.toLowerCase(),
      price: Number(euros) * 100 + Number(frac.padEnd(2, "0")),
      tags: tags.split("|").map((t) => t.trim().toLowerCase()).filter(Boolean),
    },
    stock: qty,
  };
}

/**
 * Imports `sku,name,category,price[,tags][,stock]`. New skus are added (and stocked);
 * existing skus cannot be changed in the core catalog, so they only get their stock
 * updated when a stock value is given, otherwise they are skipped. Invalid rows are
 * reported and never applied; a dry run validates without changing anything.
 */
export async function importProducts(p: Platform, csv: string, opts: { dryRun: boolean; actor: string }): Promise<ImportReport> {
  const { catalog, inventory } = p.deps;
  const table = readCsvTable(csv, ["sku", "name", "category", "price"]);
  const report = emptyReport(opts.dryRun);
  const seen = new Set<string>();
  for (const { line, values } of table.rows) {
    const check = new RowCheck(line);
    const row = parseRow(values, check);
    if (row && seen.has(row.product.sku)) check.fail("sku", `duplicate sku ${row.product.sku} in file`);
    if (!row || !check.ok) {
      report.errors.push(...check.issues);
      continue;
    }
    seen.add(row.product.sku);
    const exists = catalog.get(row.product.sku) !== undefined;
    if (exists && row.stock === undefined) {
      report.skipped++;
      report.notes.push({ line, field: "sku", message: `${row.product.sku} already exists; skipped` });
      continue;
    }
    if (!opts.dryRun) {
      if (!exists) catalog.add(row.product);
      if (row.stock !== undefined) await inventory.setStock(row.product.sku, row.stock);
    }
    if (exists) report.updated++;
    else report.created++;
  }
  if (!opts.dryRun && (report.created || report.updated)) {
    p.bus.emit("catalog.imported", { created: report.created, updated: report.updated, actor: opts.actor, at: p.clock.now().toISOString() });
  }
  return report;
}
