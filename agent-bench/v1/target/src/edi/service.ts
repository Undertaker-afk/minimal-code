import type { EdiDocument, EdiDocumentType, PoDocument, InvoiceDocument, AsnDocument, EdiValidationIssue, EdiValidationResult, PositionalSpec } from "./types";
import { parseEdiDocument, parseTypedDocument } from "./parser";
import { validateEdiDocument } from "./validator";
import { formatEdiDocument, formatPoDocument, formatInvoiceDocument, formatAsnDocument } from "./formatter";

export interface EdiService {
  parse(text: string, spec: PositionalSpec): EdiDocument;
  parseTyped(text: string, spec: PositionalSpec): EdiDocumentType;
  validate(doc: EdiDocument, spec: PositionalSpec): EdiValidationResult;
  format(doc: EdiDocument, spec: PositionalSpec): string;
  formatPo(po: PoDocument, spec: PositionalSpec): string;
  formatInvoice(inv: InvoiceDocument, spec: PositionalSpec): string;
  formatAsn(asn: AsnDocument, spec: PositionalSpec): string;
}

export function createEdiService(): EdiService {
  return {
    parse(text, spec) {
      return parseEdiDocument(text, spec);
    },
    parseTyped(text, spec) {
      const doc = parseEdiDocument(text, spec);
      return parseTypedDocument(doc);
    },
    validate(doc, spec) {
      return validateEdiDocument(doc, spec);
    },
    format(doc, spec) {
      return formatEdiDocument(doc, spec);
    },
    formatPo(po, spec) {
      return formatPoDocument(po, spec);
    },
    formatInvoice(inv, spec) {
      return formatInvoiceDocument(inv, spec);
    },
    formatAsn(asn, spec) {
      return formatAsnDocument(asn, spec);
    },
  };
}

export const defaultPositionalSpec: PositionalSpec = {
  fieldSep: "*",
  segmentSep: "~\n",
  decimalSep: ".",
  positional: false,
};
