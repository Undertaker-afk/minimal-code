import { describe, expect, test } from "bun:test";
import { createImportExportModule } from "../../src/import";
import { caller, customer, platform, staff } from "../search/helpers";
import { fakeCustomers } from "./fake-customers";

const PRODUCTS_CSV = [
  "sku,name,category,price,tags,stock",
  'NEW-001,"Oolong, Roasted",Tea,6.90,oolong|roasted,12',
  "NEW-002,Bad Price,tea,abc,,",
  "TEA-001,Green Tea Sencha,tea,4.50,,",
  "TEA-002,Black Tea Assam,tea,3.90,,40",
  "NEW-001,Duplicate,tea,1,,",
  ",No Sku,tea,1,,-2",
].join("\n");

describe("product import", () => {
  test("creates, updates stock, skips existing and reports errors with lines", async () => {
    const p = platform();
    const events: unknown[] = [];
    p.bus.on("catalog.imported", (e) => void events.push(e));
    const m = createImportExportModule(p, { customers: fakeCustomers() });
    const r = await m.importProducts(PRODUCTS_CSV, { actor: "staff@shop.test" });
    expect(r).toMatchObject({ dryRun: false, created: 1, updated: 1, skipped: 1 });
    expect(r.errors).toEqual([
      { line: 3, field: "price", message: 'invalid price "abc" (euros, e.g. 4.50)' },
      { line: 6, field: "sku", message: "duplicate sku NEW-001 in file" },
      { line: 7, field: "sku", message: "must be 2-32 letters, digits or dashes" },
      { line: 7, field: "stock", message: "must be a non-negative integer" },
    ]);
    expect(p.deps.catalog.get("NEW-001")).toEqual({ sku: "NEW-001", name: "Oolong, Roasted", category: "tea", price: 690, tags: ["oolong", "roasted"] });
    expect(p.deps.inventory.available("NEW-001")).toBe(12);
    expect(p.deps.inventory.available("TEA-002")).toBe(40);
    expect(events).toEqual([{ created: 1, updated: 1, actor: "staff@shop.test", at: "2026-01-05T09:00:00.000Z" }]);
  });

  test("dry run validates without changing anything", async () => {
    const p = platform();
    const m = createImportExportModule(p, { customers: fakeCustomers() });
    const r = await m.importProducts(PRODUCTS_CSV, { dryRun: true });
    expect(r).toMatchObject({ dryRun: true, created: 1, updated: 1, skipped: 1 });
    expect(p.deps.catalog.get("NEW-001")).toBeUndefined();
    expect(p.deps.inventory.available("TEA-002")).toBe(10);
  });

  test("accepts comma decimals and whole euros", async () => {
    const p = platform();
    await createImportExportModule(p, { customers: fakeCustomers() }).importProducts('sku,name,category,price\nA-1,A,x,"4,5"\nA-2,B,x,7\n');
    expect([p.deps.catalog.get("A-1")?.price, p.deps.catalog.get("A-2")?.price]).toEqual([450, 700]);
  });
});

describe("customer import", () => {
  test("creates customers, skips known emails, validates fields", () => {
    const customers = fakeCustomers();
    customers.create({ email: "known@x.test", name: "Known" });
    const m = createImportExportModule(platform(), { customers });
    const r = m.importCustomers(
      "email,name,phone,marketingOptIn\nAnna@X.test,Anna,+49 30 1234567,ja\nknown@x.test,Known,,\nnot-an-email,Bob,,maybe\nanna@x.test,Anna 2,,\n",
    );
    expect(r).toMatchObject({ created: 1, skipped: 1 });
    expect(r.errors.map((e) => [e.line, e.field])).toEqual([[4, "email"], [4, "marketingOptIn"], [5, "email"]]);
    expect(customers.rows[1]).toMatchObject({ email: "anna@x.test", name: "Anna", phone: "+49 30 1234567", marketingOptIn: true });
  });
});

describe("import routes", () => {
  test("require staff and honour dryRun", async () => {
    const p = platform();
    const call = caller(p, createImportExportModule(p, { customers: fakeCustomers() }).register);
    const csv = "sku,name,category,price\nNEW-9,Thing,misc,1.00\n";
    expect((await call("POST", "/api/admin/import/products", { body: csv })).status).toBe(401);
    expect((await call("POST", "/api/admin/import/products", { body: csv, principal: customer })).status).toBe(403);
    const dry = await call("POST", "/api/admin/import/products?dryRun=1", { body: csv, principal: staff });
    expect(await dry.json()).toMatchObject({ dryRun: true, created: 1 });
    expect(p.deps.catalog.get("NEW-9")).toBeUndefined();
    const res = await call("POST", "/api/admin/import/products", { body: csv, principal: staff });
    expect((await res.json()).created).toBe(1);
    expect(p.deps.catalog.get("NEW-9")?.price).toBe(100);
  });

  test("customer import route and bad CSV", async () => {
    const p = platform();
    const customers = fakeCustomers();
    const call = caller(p, createImportExportModule(p, { customers }).register);
    const ok = await call("POST", "/api/admin/import/customers", { body: "email,name\na@b.test,A\n", principal: staff });
    expect((await ok.json()).created).toBe(1);
    const bad = await call("POST", "/api/admin/import/customers", { body: "name\nA\n", principal: staff });
    expect(bad.status).toBe(400);
    expect((await bad.json()).error).toContain("email");
  });
});
