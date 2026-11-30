import { DomainError } from "../util/result";

export interface CsvRow {
  /** 1-based physical line where the record starts. */
  line: number;
  fields: string[];
}

/**
 * RFC 4180-style reader: quoted fields, `""` escapes, CRLF or LF line ends and line breaks
 * inside quoted fields. Blank lines are skipped. Independent of the core `src/csv.ts`.
 */
export function readCsvRecords(text: string): CsvRow[] {
  const rows: CsvRow[] = [];
  let fields: string[] = [];
  let field = "";
  let quoted = false;
  let line = 1;
  let start = 1;
  let quoteLine = 0;
  const endRecord = () => {
    fields.push(field);
    if (!(fields.length === 1 && fields[0].trim() === "")) rows.push({ line: start, fields });
    fields = [];
    field = "";
  };
  const src = text.startsWith("﻿") ? text.slice(1) : text;
  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (quoted) {
      if (c === '"' && src[i + 1] === '"') {
        field += '"';
        i++;
      } else if (c === '"') quoted = false;
      else {
        if (c === "\n") line++;
        field += c;
      }
    } else if (c === '"' && field.trim() === "") {
      quoted = true;
      field = "";
      quoteLine = line;
    } else if (c === ",") {
      fields.push(field);
      field = "";
    } else if (c === "\n" || c === "\r") {
      if (c === "\r" && src[i + 1] === "\n") i++;
      endRecord();
      line++;
      start = line;
    } else field += c;
  }
  if (quoted) throw DomainError.invalid(`unterminated quoted field starting on line ${quoteLine}`);
  if (field !== "" || fields.length) endRecord();
  return rows;
}

export interface CsvTable {
  header: string[];
  rows: { line: number; values: Record<string, string> }[];
}

/** Reads a CSV with a header row into records keyed by lower-cased, trimmed column name. */
export function readCsvTable(text: string, required: string[]): CsvTable {
  const [head, ...body] = readCsvRecords(text);
  if (!head) throw DomainError.invalid("CSV is empty");
  const header = head.fields.map((h) => h.trim().toLowerCase());
  const missing = required.filter((c) => !header.includes(c));
  if (missing.length) throw DomainError.invalid(`missing column(s): ${missing.join(", ")}`);
  return {
    header,
    rows: body.map((r) => ({
      line: r.line,
      values: Object.fromEntries(header.map((h, i) => [h, (r.fields[i] ?? "").trim()])),
    })),
  };
}
