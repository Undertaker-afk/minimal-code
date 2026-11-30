import type { IEdiSegment, EdiDocument, PoDocument, InvoiceDocument, AsnDocument, PositionalSpec } from "./types";

/** Format a single segment with the given spec */
export function formatSegment(code: string, fields: string[], spec: PositionalSpec): string {
  const { fieldSep, positional, fieldWidths } = spec;
  if (positional && fieldWidths) {
    const padded = fields.map((f, i) => {
      const w = fieldWidths[i] ?? Math.max(f.length, 10);
      return f.length > w ? f.slice(0, w) : f.padEnd(w, " ");
    });
    return code + fieldSep + padded.join(fieldSep);
  }
  return [code, ...fields].join(fieldSep);
}

/** Format an EDI document to string */
export function formatEdiDocument(doc: EdiDocument, spec: PositionalSpec): string {
  const lines: string[] = [];
  for (const seg of doc.header) {
    lines.push(formatSegment(seg.code, seg.fields, spec));
  }
  for (const seg of doc.records) {
    lines.push(formatSegment(seg.code, seg.fields, spec));
  }
  for (const seg of doc.trailer) {
    lines.push(formatSegment(seg.code, seg.fields, spec));
  }
  return lines.join(spec.segmentSep) + spec.segmentSep;
}

/** Format a PO document to EDI */
export function formatPoDocument(po: PoDocument, spec: PositionalSpec): string {
  const doc: EdiDocument = {
    transactionSet: "po",
    version: "004010",
    controllingAgent: po.seller.id,
    functionalGroup: "PO",
    controlNumber: po.poNumber,
    createdAt: po.orderDate,
    header: [
      { code: "ISA", fields: ["00", "          ", "00", "          ", "ZZ", po.seller.id.padEnd(15), "ZZ", po.buyer.id.padEnd(15), "230101", "1200", "U", "00401", "000000001", "0", "P", ">"], position: 0 },
      { code: "GS", fields: ["PO", po.seller.id, po.buyer.id, po.orderDate.replace(/-/g, ""), "1200", "1", "X", "004010"], position: 1 },
      { code: "ST", fields: ["850", po.poNumber], position: 2 },
      { code: "BEG", fields: ["00", "SA", po.poNumber, "", po.orderDate.replace(/-/g, "")], position: 3 },
    ],
    records: [
      { code: "N1", fields: ["ST", po.seller.name, "92", po.seller.id], position: 4 },
      { code: "N1", fields: ["BT", po.buyer.name, "92", po.buyer.id], position: 5 },
      ...po.lines.map((l, i) => ({ code: "PO1", fields: [String(l.lineNumber), String(l.quantity), "EA", (l.unitPrice / 100).toFixed(2), "", "VP", l.sku, l.description], position: 6 + i })),
      { code: "CTT", fields: [String(po.lines.length), (po.totals.grandTotal / 100).toFixed(2)], position: 6 + po.lines.length },
    ],
    trailer: [
      { code: "SE", fields: [String(6 + po.lines.length + 1), po.poNumber], position: 7 + po.lines.length },
      { code: "GE", fields: ["1", "1"], position: 8 + po.lines.length },
      { code: "IEA", fields: ["1", "000000001"], position: 9 + po.lines.length },
    ],
  };
  return formatEdiDocument(doc, spec);
}

/** Format an Invoice document to EDI */
export function formatInvoiceDocument(inv: InvoiceDocument, spec: PositionalSpec): string {
  const doc: EdiDocument = {
    transactionSet: "invoice",
    version: "004010",
    controllingAgent: inv.seller.id,
    functionalGroup: "IN",
    controlNumber: inv.invoiceNumber,
    createdAt: inv.invoiceDate,
    header: [
      { code: "ISA", fields: ["00", "          ", "00", "          ", "ZZ", inv.seller.id.padEnd(15), "ZZ", inv.buyer.id.padEnd(15), "230101", "1200", "U", "00401", "000000001", "0", "P", ">"], position: 0 },
      { code: "GS", fields: ["IN", inv.seller.id, inv.buyer.id, inv.invoiceDate.replace(/-/g, ""), "1200", "1", "X", "004010"], position: 1 },
      { code: "ST", fields: ["810", inv.invoiceNumber], position: 2 },
      { code: "BIG", fields: [inv.invoiceDate.replace(/-/g, ""), inv.invoiceNumber, inv.dueDate.replace(/-/g, ""), inv.invoiceNumber], position: 3 },
    ],
    records: [
      { code: "N1", fields: ["SE", inv.seller.name, "92", inv.seller.id], position: 4 },
      { code: "N1", fields: ["BT", inv.buyer.name, "92", inv.buyer.id], position: 5 },
      ...inv.lines.map((l, i) => ({ code: "IT1", fields: [String(l.lineNumber), String(l.quantity), "EA", (l.unitPrice / 100).toFixed(2), "", "VP", l.sku, l.description ?? ""], position: 6 + i })),
      { code: "TDS", fields: [(inv.totals.grandTotal / 100).toFixed(2)], position: 6 + inv.lines.length },
    ],
    trailer: [
      { code: "SE", fields: [String(6 + inv.lines.length + 1), inv.invoiceNumber], position: 7 + inv.lines.length },
      { code: "GE", fields: ["1", "1"], position: 8 + inv.lines.length },
      { code: "IEA", fields: ["1", "000000001"], position: 9 + inv.lines.length },
    ],
  };
  return formatEdiDocument(doc, spec);
}

/** Format an ASN document to EDI */
export function formatAsnDocument(asn: AsnDocument, spec: PositionalSpec): string {
  const doc: EdiDocument = {
    transactionSet: "asn",
    version: "004010",
    controllingAgent: asn.seller.id,
    functionalGroup: "SH",
    controlNumber: asn.advanceShipmentNoticeNumber,
    createdAt: asn.creationDate,
    header: [
      { code: "ISA", fields: ["00", "          ", "00", "          ", "ZZ", asn.seller.id.padEnd(15), "ZZ", asn.buyer.id.padEnd(15), "230101", "1200", "U", "00401", "000000001", "0", "P", ">"], position: 0 },
      { code: "GS", fields: ["SH", asn.seller.id, asn.buyer.id, asn.creationDate.replace(/-/g, ""), "1200", "1", "X", "004010"], position: 1 },
      { code: "ST", fields: ["856", asn.advanceShipmentNoticeNumber], position: 2 },
      { code: "BSN", fields: ["00", asn.advanceShipmentNoticeNumber, asn.creationDate.replace(/-/g, ""), "1200"], position: 3 },
    ],
    records: [
      { code: "N1", fields: ["SF", asn.seller.name, "92", asn.seller.id], position: 4 },
      { code: "N1", fields: ["ST", asn.buyer.name, "92", asn.buyer.id], position: 5 },
      ...asn.lines.map((l, i) => ({ code: "SN1", fields: [String(l.lineNumber), String(l.quantityShipped), l.unitOfMeasure, "", "VP", l.sku], position: 6 + i })),
      { code: "TD1", fields: ["CTN25", String(asn.summary.totalCartons), "", "", "", "", (asn.summary.totalWeight / 100).toFixed(2), "LB"], position: 6 + asn.lines.length },
    ],
    trailer: [
      { code: "SE", fields: [String(6 + asn.lines.length + 1), asn.advanceShipmentNoticeNumber], position: 7 + asn.lines.length },
      { code: "GE", fields: ["1", "1"], position: 8 + asn.lines.length },
      { code: "IEA", fields: ["1", "000000001"], position: 9 + asn.lines.length },
    ],
  };
  return formatEdiDocument(doc, spec);
}
