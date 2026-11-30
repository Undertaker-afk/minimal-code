import { describe, expect, test } from "bun:test";
import { csvField, writeCsv } from "../../src/export/csv-writer";
import { writeNdjson } from "../../src/export/ndjson";
import { createImportExportModule } from "../../src/import";
import { readCsvRecords } from "../../src/import/csv-reader";
import { fakeCustomers } from "../import/fake-customers";
import { caller, customer, platform, staff } from "../search/helpers";

describe("writers", () => {
  test("csv escapes delimiters, quotes, newlines and formula prefixes", () => {
    expect(csvField('a "b", c')).toBe('"a ""b"", c"');
    expect(csvField("x\ny")).toBe('"x\ny"');
    expect(csvField("=SUM(A1)")).toBe("'=SUM(A1)");
    expect(csvField("-5")).toBe("-5");
    expect(csvField(undefined)).toBe("");
    expect(writeCsv([{ header: "n", value: (r: number) => r }], [1, 2])).toBe("n\r\n1\r\n2\r\n");
  });

  test("ndjson writes one object per line", () => {
    expect(writeNdjson([{ a: 1 }, { b: "x\ny" }])).toBe('{"a":1}\n{"b":"x\\ny"}\n');
    expect(writeNdjson([])).toBe("");
  });
});

describe("exports", () => {
  test("products.csv round-trips through the importer's reader", async () => {
    const p = platform();
    const m = createImportExportModule(p, { customers: fakeCustomers() });
    const records = readCsvRecords(m.exporters.productsCsv());
    expect(records[0].fields).toEqual(["sku", "name", "category", "price", "tags", "stock"]);
    expect(records.find((r) => r.fields[0] === "TEA-001")?.fields).toEqual(["TEA-001", "Green Tea Sencha", "tea", "4.50", "green|organic", "10"]);
  });

  test("orders default to core orders and accept enriched rows", async () => {
    const p = platform();
    const base = createImportExportModule(p, { customers: fakeCustomers() });
    expect(base.exporters.ordersNdjson()).toBe("");
    const row = { id: "o1", cartId: "c1", lines: [{ sku: "TEA-001", category: "tea", unitPrice: 450, qty: 2 }], totals: { subtotal: 900, discount: 0, total: 900 }, createdAt: "2026-01-05T09:00:00.000Z", status: "paid", email: "a@b.test", country: "DE", grandTotal: 1390 };
    const m = createImportExportModule(p, { customers: fakeCustomers(), orders: () => [row] });
    expect(m.exporters.ordersCsv().split("\r\n")[1]).toBe("o1,2026-01-05T09:00:00.000Z,paid,a@b.test,DE,2,9.00,0.00,9.00,13.90");
    expect(JSON.parse(m.exporters.ordersNdjson())).toEqual(row);
  });

  test("export routes are staff-only and set content types", async () => {
    const p = platform();
    const customers = fakeCustomers();
    customers.create({ email: "a@b.test", name: "A" });
    const call = caller(p, createImportExportModule(p, { customers }).register);
    expect((await call("GET", "/api/admin/export/products.csv", { principal: customer })).status).toBe(403);
    const csv = await call("GET", "/api/admin/export/products.csv", { principal: staff });
    expect(csv.headers.get("content-type")).toContain("text/csv");
    expect(csv.headers.get("content-disposition")).toContain("products.csv");
    const nd = await call("GET", "/api/admin/export/customers.ndjson", { principal: staff });
    expect(nd.headers.get("content-type")).toContain("ndjson");
    expect(JSON.parse(await nd.text()).email).toBe("a@b.test");
    expect((await call("GET", "/api/admin/export/orders.csv", { principal: staff })).status).toBe(200);
  });
});
