/** Newline-delimited JSON: one compact object per line, trailing newline when non-empty. */
export function writeNdjson(rows: Iterable<unknown>): string {
  let out = "";
  for (const row of rows) out += `${JSON.stringify(row)}\n`;
  return out;
}
