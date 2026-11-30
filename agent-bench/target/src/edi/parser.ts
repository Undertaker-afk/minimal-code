import type { IEdiSegment, EdiDocument, EdiDocumentType, PoDocument, InvoiceDocument, AsnDocument, PoLine, InvoiceLine, AsnLine, EdiValidationIssue, EdiValidationResult, PositionalParseResult, PositionalSpec } from "./types";

/** Read a single positional segment from text at startIndex */
export function parsePositionalSegment(text: string, startIndex: number, spec: PositionalSpec): PositionalParseResult {
  const { fieldSep, segmentSep, positional, fieldWidths } = spec;
  const remainder = text.slice(startIndex);
  const segEnd = remainder.indexOf(segmentSep);
  const segmentText = segEnd === -1 ? remainder : remainder.slice(0, segEnd);
  const afterSegment = segEnd === -1 ? "" : remainder.slice(segEnd + segmentSep.length);

  let fields: string[] = [];
  if (positional && fieldWidths) {
    let offset = 0;
    for (const width of fieldWidths) {
      fields.push(segmentText.slice(offset, offset + width).trim());
      offset += width;
    }
  } else {
    fields = segmentText.split(fieldSep).map(f => f.trim());
  }

  return { fields, segmentIndex: 0, remainder: afterSegment };
}

/** Normalize a ST segment code to our internal type */
function normalizeTransactionSet(code: string): EdiDocument["transactionSet"] {
  switch (code) {
    case "850": return "po";
    case "810": return "invoice";
    case "856": return "asn";
    case "po":
    case "invoice":
    case "asn":
    case "order":
    case "payment":
      return code;
    default:
      return "order";
  }
}

/** Parse a full EDI document from text */
export function parseEdiDocument(text: string, spec: PositionalSpec): EdiDocument {
  const records: IEdiSegment[] = [];
  const header: IEdiSegment[] = [];
  const trailer: IEdiSegment[] = [];
  let pos = 0;
  let segmentIndex = 0;
  let transactionSet: EdiDocument["transactionSet"] = "order";
  let version = "";
  let controllingAgent = "";
  let functionalGroup = "";
  let controlNumber = "";
  let createdAt = "";

  while (pos < text.length) {
    const result = parsePositionalSegment(text, pos, spec);
    const { fields, remainder } = result;
    if (fields.length === 0 || (fields.length === 1 && fields[0] === "")) {
      pos = text.length - remainder.length;
      continue;
    }

    const code = fields[0] ?? "";
    const seg: IEdiSegment = { code, fields: fields.slice(1), position: segmentIndex };

    if (code === "ISA" || code === "GS" || code === "ST") {
      header.push(seg);
      if (code === "ISA") controllingAgent = fields[6] ?? "";
      if (code === "GS") functionalGroup = fields[1] ?? "";
      if (code === "ST") {
        transactionSet = normalizeTransactionSet(fields[1] ?? "order");
        controlNumber = fields[2] ?? "";
        version = fields[3] ?? "";
      }
    } else if (code === "SE" || code === "GE" || code === "IEA") {
      trailer.push(seg);
    } else {
      if (code === "BEG") createdAt = fields[3] ?? createdAt;
      records.push(seg);
    }

    segmentIndex++;
    pos = text.length - remainder.length;
  }

  return { transactionSet, version, controllingAgent, functionalGroup, controlNumber, createdAt, records, header, trailer };
}

/** Dispatch parse to the right document type */
export function parseTypedDocument(doc: EdiDocument): EdiDocumentType {
  switch (doc.transactionSet) {
    case "po": return parsePoDocument(doc);
    case "invoice": return parseInvoiceDocument(doc);
    case "asn": return parseAsnDocument(doc);
    default: return parsePoDocument(doc);
  }
}

/* ---- Document-type parsers follow ---- */

/** Parse a Purchase Order (850) */
export function parsePoDocument(doc: EdiDocument): PoDocument {
  const lines: PoLine[] = [];
  let poNumber = "";
  let orderDate = "";
  let dueDate: string | undefined;
  let seller = { id: "", name: "" };
  let buyer = { id: "", name: "" };
  let subTotal = 0;
  let tax = 0;
  let grandTotal = 0;

  for (const seg of doc.records) {
    if (seg.code === "BEG") {
      poNumber = seg.fields[1] ?? "";
      orderDate = seg.fields[3] ?? "";
    }
    if (seg.code === "DTM" && seg.fields.length > 1 && seg.fields[0] === "002") {
      dueDate = seg.fields[1];
    }
    if (seg.code === "N1") {
      const role = seg.fields[0] ?? "";
      const name = seg.fields[1] ?? "";
      const id = seg.fields[3] ?? "";
      if (role === "ST") seller = { id, name };
      if (role === "BT") buyer = { id, name };
    }
    if (seg.code === "PO1") {
      const lineNumber = parseInt(seg.fields[0] ?? "0", 10);
      const quantity = parseInt(seg.fields[1] ?? "0", 10);
      const unitPrice = Math.round(parseFloat(seg.fields[3] ?? "0") * 100);
      const sku = seg.fields[5] ?? seg.fields[6] ?? "";
      const description = seg.fields[7] ?? "";
      lines.push({ lineNumber, quantity, unitPrice, sku, description });
    }
    if (seg.code === "CTT") {
      grandTotal = Math.round(parseFloat(seg.fields[1] ?? "0") * 100);
    }
  }

  subTotal = lines.reduce((s, l) => s + l.quantity * l.unitPrice, 0);
  tax = grandTotal > subTotal ? grandTotal - subTotal : 0;

  return { documentType: "850", seller, buyer, poNumber, orderDate, dueDate, lines, totals: { subTotal, tax, grandTotal } };
}

/** Parse an Invoice (810/INVOICE) */
export function parseInvoiceDocument(doc: EdiDocument): InvoiceDocument {
  const lines: InvoiceLine[] = [];
  let invoiceNumber = "";
  let invoiceDate = "";
  let dueDate = "";
  let seller = { id: "", name: "" };
  let buyer = { id: "", name: "" };
  let subTotal = 0;
  let tax = 0;
  let grandTotal = 0;
  let vatRate = 0;
  let vatAmount = 0;

  for (const seg of doc.records) {
    if (seg.code === "BIG") {
      invoiceDate = seg.fields[0] ?? "";
      invoiceNumber = seg.fields[1] ?? "";
      dueDate = seg.fields[3] ?? "";
    }
    if (seg.code === "N1") {
      const role = seg.fields[0] ?? "";
      const name = seg.fields[1] ?? "";
      const id = seg.fields[3] ?? "";
      if (role === "SE") seller = { id, name };
      if (role === "BT") buyer = { id, name };
    }
    if (seg.code === "IT1") {
      const lineNumber = parseInt(seg.fields[0] ?? "0", 10);
      const quantity = parseInt(seg.fields[1] ?? "0", 10);
      const unitPrice = Math.round(parseFloat(seg.fields[3] ?? "0") * 100);
      const sku = seg.fields[5] ?? seg.fields[6] ?? "";
      const description = seg.fields[7] ?? "";
      lines.push({ lineNumber, quantity, unitPrice, sku, description });
    }
    if (seg.code === "TDS") {
      grandTotal = Math.round(parseFloat(seg.fields[0] ?? "0") * 100);
    }
    if (seg.code === "TXI") {
      vatRate = parseFloat(seg.fields[2] ?? "0");
      vatAmount = Math.round(parseFloat(seg.fields[1] ?? "0") * 100);
    }
  }

  subTotal = lines.reduce((s, l) => s + l.quantity * l.unitPrice, 0);
  if (vatAmount === 0 && grandTotal > subTotal) vatAmount = grandTotal - subTotal;
  tax = vatAmount;

  // Determining the invoice document type from version or BIG
  const docType = (doc.version?.includes("101") ? "101" : doc.version?.includes("115") ? "115" : "110") as InvoiceDocument["documentType"];
  return { documentType: docType, seller, buyer, invoiceNumber, invoiceDate, dueDate, lines, totals: { subTotal, tax, grandTotal }, taxInfo: vatRate ? { vatRate, vatAmount } : undefined };
}

/** Parse an ASN (856) */
export function parseAsnDocument(doc: EdiDocument): AsnDocument {
  const lines: AsnLine[] = [];
  let advanceShipmentNoticeNumber = "";
  let creationDate = "";
  let expectedDeliveryDate = "";
  let seller = { id: "", name: "" };
  let buyer = { id: "", name: "" };
  let totalCartons = 0;
  let totalUnits = 0;
  let totalWeight = 0;

  for (const seg of doc.records) {
    if (seg.code === "BSN") {
      advanceShipmentNoticeNumber = seg.fields[1] ?? "";
      creationDate = seg.fields[2] ?? "";
    }
    if (seg.code === "DTM" && seg.fields.length > 1 && seg.fields[0] === "017") {
      expectedDeliveryDate = seg.fields[1] ?? "";
    }
    if (seg.code === "N1") {
      const role = seg.fields[0] ?? "";
      const name = seg.fields[1] ?? "";
      const id = seg.fields[3] ?? "";
      if (role === "SF") seller = { id, name };
      if (role === "ST") buyer = { id, name };
    }
    if (seg.code === "SN1") {
      const lineNumber = lines.length + 1;
      const quantityShipped = parseInt(seg.fields[1] ?? "0", 10);
      const unitOfMeasure = seg.fields[2] ?? "EA";
      const sku = seg.fields[4] ?? "";
      lines.push({ lineNumber, quantityShipped, sku, unitOfMeasure });
      totalUnits += quantityShipped;
    }
    if (seg.code === "TD1") {
      totalCartons = parseInt(seg.fields[1] ?? "0", 10);
      totalWeight = Math.round(parseFloat(seg.fields[6] ?? "0") * 100);
    }
  }

  return { documentType: "856", seller, buyer, advanceShipmentNoticeNumber, creationDate, expectedDeliveryDate, lines, summary: { totalCartons, totalUnits, totalWeight } };
}
