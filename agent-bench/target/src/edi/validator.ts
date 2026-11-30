import type { EdiDocument, EdiValidationIssue, EdiValidationResult, PositionalSpec } from "./types";

/** Validate that an EDI document has required fields based on transaction set */
export function validateEdiDocument(doc: EdiDocument, spec: PositionalSpec): EdiValidationResult {
  const issues: EdiValidationIssue[] = [];

  // All documents need ISA/GS headers
  if (!doc.header.some(s => s.code === "ISA")) {
    issues.push({ code: "missing_header", message: "Missing ISA (interchange control) header", severity: "error" });
  }
  if (!doc.header.some(s => s.code === "GS")) {
    issues.push({ code: "missing_group", message: "Missing GS (functional group) header", severity: "error" });
  }

  // Transaction-set specific validations
  if (doc.transactionSet === "po") {
    if (!doc.records.some(s => s.code === "BEG")) issues.push({ code: "missing_beg", message: "Missing BEG segment in PO", severity: "error" });
    if (!doc.records.some(s => s.code === "PO1")) issues.push({ code: "missing_po1", message: "Missing PO1 line items in PO", severity: "error" });
    if (!doc.records.some(s => s.code === "CTT")) issues.push({ code: "missing_ctt", message: "Missing CTT totals segment in PO", severity: "error" });
  }
  if (doc.transactionSet === "invoice") {
    if (!doc.records.some(s => s.code === "BIG")) issues.push({ code: "missing_big", message: "Missing BIG segment in invoice", severity: "error" });
    if (!doc.records.some(s => s.code === "IT1")) issues.push({ code: "missing_it1", message: "Missing IT1 line items in invoice", severity: "error" });
    if (!doc.records.some(s => s.code === "TDS")) issues.push({ code: "missing_tds", message: "Missing TDS totals segment in invoice", severity: "error" });
  }
  if (doc.transactionSet === "asn") {
    if (!doc.records.some(s => s.code === "BSN")) issues.push({ code: "missing_bsn", message: "Missing BSN segment in ASN", severity: "error" });
    if (!doc.records.some(s => s.code === "SN1")) issues.push({ code: "missing_sn1", message: "Missing SN1 line items in ASN", severity: "error" });
    if (!doc.records.some(s => s.code === "TD1")) issues.push({ code: "missing_td1", message: "Missing TD1 summary segment in ASN", severity: "error" });
  }

  return { valid: issues.length === 0, document: doc, issues };
}
