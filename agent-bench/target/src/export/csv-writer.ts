export type CsvValue = string | number | boolean | undefined | null;

/** Quotes a field when it contains a delimiter, quote or line break; neutralises spreadsheet formulas. */
export function csvField(value: CsvValue): string {
  if (value === undefined || value === null) return "";
  let s = String(value);
  if (typeof value === "string" && /^[=+\-@\t\r]/.test(s) && !/^-?\d/.test(s)) s = `'${s}`;
  return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}

/** Writes a CSV document with CRLF line ends (RFC 4180). */
export function writeCsv<T>(columns: { header: string; value: (row: T) => CsvValue }[], rows: Iterable<T>): string {
  const lines = [columns.map((c) => csvField(c.header)).join(",")];
  for (const row of rows) lines.push(columns.map((c) => csvField(c.value(row))).join(","));
  return `${lines.join("\r\n")}\r\n`;
}
