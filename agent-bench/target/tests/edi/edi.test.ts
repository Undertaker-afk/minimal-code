import { describe, expect, test } from "bun:test";
import { createEdiModule, defaultPositionalSpec } from "../../src/edi";

const spec = { ...defaultPositionalSpec, segmentSep: "~\n" };

describe("edi service", () => {
  test("parse and validate PO document", () => {
    const mod = createEdiModule();
    const text = [
      "ISA*00*          *00*          *ZZ*SENDER         *ZZ*RECEIVER       *230101*1200*U*00401*000000001*0*P*>",
      "GS*PO*SENDER*RECEIVER*20230101*1200*1*X*004010",
      "ST*850*0001",
      "BEG*00*SA*PO12345**20230101",
      "N1*ST*Seller*92*S1",
      "N1*BT*Buyer*92*B1",
      "PO1*1*10*EA*5.00**VP*SKU-1*Widget",
      "CTT*1*50.00",
      "SE*8*0001",
      "GE*1*1",
      "IEA*1*000000001",
    ].join("~\n") + "~\n";

    const doc = mod.service.parse(text, spec);
    expect(doc.transactionSet).toBe("po");
    expect(doc.records.some((r) => r.code === "PO1")).toBe(true);
    const result = mod.service.validate(doc, spec);
    expect(result.valid).toBe(true);
    expect(result.issues).toHaveLength(0);
  });

  test("validate PO missing PO1 is invalid", () => {
    const mod = createEdiModule();
    const text = [
      "ISA*00*          *00*          *ZZ*SENDER         *ZZ*RECEIVER       *230101*1200*U*00401*000000001*0*P*>",
      "GS*PO*SENDER*RECEIVER*20230101*1200*1*X*004010",
      "ST*850*0001",
      "BEG*00*SA*PO12345**20230101",
      "CTT*0*0.00",
      "SE*5*0001",
      "GE*1*1",
      "IEA*1*000000001",
    ].join("~\n") + "~\n";
    const doc = mod.service.parse(text, spec);
    const result = mod.service.validate(doc, spec);
    expect(result.valid).toBe(false);
    expect(result.issues.some((i) => i.code === "missing_po1")).toBe(true);
  });

  test("parse and validate invoice document", () => {
    const mod = createEdiModule();
    const text = [
      "ISA*00*          *00*          *ZZ*SENDER         *ZZ*RECEIVER       *230101*1200*U*00401*000000001*0*P*>",
      "GS*IN*SENDER*RECEIVER*20230101*1200*1*X*004010",
      "ST*810*0001",
      "BIG*20230101*INV001**20230115",
      "N1*SE*Seller*92*S1",
      "N1*BT*Buyer*92*B1",
      "IT1*1*2*EA*10.00**VP*SKU-1*Widget",
      "TDS*2000",
      "SE*8*0001",
      "GE*1*1",
      "IEA*1*000000001",
    ].join("~\n") + "~\n";
    const doc = mod.service.parse(text, spec);
    expect(doc.transactionSet).toBe("invoice");
    const result = mod.service.validate(doc, spec);
    expect(result.valid).toBe(true);
  });

  test("parse and validate ASN document", () => {
    const mod = createEdiModule();
    const text = [
      "ISA*00*          *00*          *ZZ*SENDER         *ZZ*RECEIVER       *230101*1200*U*00401*000000001*0*P*>",
      "GS*SH*SENDER*RECEIVER*20230101*1200*1*X*004010",
      "ST*856*0001",
      "BSN*00*ASN001*20230101*1200",
      "N1*SF*Seller*92*S1",
      "N1*ST*Buyer*92*B1",
      "SN1*1*5*EA**VP*SKU-1",
      "TD1*CTN25*2****10*LB",
      "SE*8*0001",
      "GE*1*1",
      "IEA*1*000000001",
    ].join("~\n") + "~\n";
    const doc = mod.service.parse(text, spec);
    expect(doc.transactionSet).toBe("asn");
    const result = mod.service.validate(doc, spec);
    expect(result.valid).toBe(true);
  });

  test("format round-trips PO through parse", () => {
    const mod = createEdiModule();
    const po = {
      documentType: "850" as const,
      seller: { id: "S1", name: "Seller" },
      buyer: { id: "B1", name: "Buyer" },
      poNumber: "PO1",
      orderDate: "2023-01-01",
      lines: [{ lineNumber: 1, quantity: 2, unitPrice: 500, sku: "SKU-1", description: "Widget" }],
      totals: { subTotal: 1000, tax: 0, grandTotal: 1000 },
    };
    const text = mod.service.formatPo(po, spec);
    expect(text).toContain("PO1");
    const doc = mod.service.parse(text, spec);
    expect(doc.records.some((r) => r.code === "PO1")).toBe(true);
  });
});
