import type { Cents } from "../money";

export type TransactionSet = "po" | "invoice" | "asn" | "order" | "payment";

export interface IEdiSegment {
  code: string;
  fields: string[];
  position: number;
}

export interface EdiDocument {
  transactionSet: TransactionSet;
  version: string;
  controllingAgent: string;
  functionalGroup: string;
  controlNumber: string;
  createdAt: string;
  records: IEdiSegment[];
  header: IEdiSegment[];
  trailer: IEdiSegment[];
}

export interface PoLine {
  lineNumber: number;
  quantity: number;
  unitPrice: Cents;
  sku: string;
  description: string;
}

export interface PoDocument {
  documentType: "850"; // Purchase Order
  seller: { id: string; name: string; };
  buyer: { id: string; name: string; };
  poNumber: string;
  orderDate: string;
  dueDate?: string;
  lines: PoLine[];
  totals: { subTotal: Cents; tax: Cents; grandTotal: Cents; };
}

export interface InvoiceLine {
  lineNumber: number;
  quantity: number;
  unitPrice: Cents;
  sku: string;
  description?: string;
}

export interface InvoiceDocument {
  documentType: "101" | "110" | "115"; // standard invoice
  seller: { id: string; name: string; };
  buyer: { id: string; name: string; };
  invoiceNumber: string;
  invoiceDate: string;
  dueDate: string;
  lines: InvoiceLine[];
  totals: { subTotal: Cents; tax: Cents; grandTotal: Cents; };
  taxInfo?: { vatRate: number; vatAmount: Cents; };
}

export interface AsnLine {
  lineNumber: number;
  quantityShipped: number;
  sku: string;
  unitOfMeasure: string;
  location?: string;
}

export interface AsnDocument {
  documentType: "856";
  seller: { id: string; name: string; };
  buyer: { id: string; name: string; };
  advanceShipmentNoticeNumber: string;
  creationDate: string;
  expectedDeliveryDate: string;
  lines: AsnLine[];
  summary: { totalCartons: number; totalUnits: number; totalWeight: Cents; };
}

export type EdiDocumentType = PoDocument | InvoiceDocument | AsnDocument;

export interface EdiValidationIssue {
  code: string;
  message: string;
  field?: string;
  position?: number;
  severity: "error" | "warning";
}

export interface EdiValidationResult {
  valid: boolean;
  document: EdiDocument;
  issues: EdiValidationIssue[];
}

/** Normalized line item that can appear across all EDI doc types */
export interface EdiLineItem {
  lineNumber: number;
  sku: string;
  quantity: number;
  unitPrice: Cents;
  description?: string;
}

/** Positional parsing results for positional EDI formats */
export interface PositionalParseResult {
  /** Parsed fields from the current segment. */
  fields: string[];
  /** The position within the document (segment number). */
  segmentIndex: number;
  /** Remaining unparsed text. */
  remainder: string;
}

/** Positional format specification for parsing/writing. */
export interface PositionalSpec {
  /** Field separator character. */
  fieldSep: string;
  /** Segment separator character. */
  segmentSep: string;
  /** Decimal point character. */
  decimalSep: string;
  /** Whether the format uses positional (fixed-width) fields. */
  positional: boolean;
  /** Width of each positional field in order, applied when positional=true. */
  fieldWidths?: number[];
  /** Index (1-based) of the field within the segment that carries the entity key. */
  keyFieldIndex?: number;
}
