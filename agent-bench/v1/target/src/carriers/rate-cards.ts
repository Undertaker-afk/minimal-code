import { DomainError } from "../util/result";
import type { ZoneId } from "./types";

export interface RateCardRow {
  serviceId: string;
  zone: ZoneId;
  minGrams: number;
  maxGrams: number;
  priceCents: number;
}

/** Parse a carrier rate card CSV. Format: serviceId,zone,minGrams,maxGrams,priceCents */
export function parseRateCardCsv(csv: string): RateCardRow[] {
  const lines = csv.split(/\r?\n/).map((l) => l.trim()).filter((l) => l.length > 0 && !l.startsWith("#"));
  if (lines.length === 0) return [];
  const header = splitCsvLine(lines[0]).map((h) => h.trim().toLowerCase());
  const expected = ["serviceid", "zone", "mingrams", "maxgrams", "pricecents"];
  for (const col of expected) {
    if (!header.includes(col)) throw DomainError.invalid(`rate card missing column: ${col}`);
  }
  const idx = (name: string) => header.indexOf(name);
  const rows: RateCardRow[] = [];
  for (let i = 1; i < lines.length; i++) {
    const cols = splitCsvLine(lines[i]);
    const serviceId = cols[idx("serviceid")]?.trim();
    const zone = cols[idx("zone")]?.trim() as ZoneId;
    const minGrams = Number(cols[idx("mingrams")]);
    const maxGrams = Number(cols[idx("maxgrams")]);
    const priceCents = Number(cols[idx("pricecents")]);
    if (!serviceId) throw DomainError.invalid(`rate card row ${i + 1}: missing serviceId`);
    if (!["domestic", "eu1", "eu2", "non_eu"].includes(zone)) throw DomainError.invalid(`rate card row ${i + 1}: invalid zone`);
    if (!Number.isInteger(minGrams) || minGrams < 0) throw DomainError.invalid(`rate card row ${i + 1}: invalid minGrams`);
    if (!Number.isInteger(maxGrams) || maxGrams < minGrams) throw DomainError.invalid(`rate card row ${i + 1}: invalid maxGrams`);
    if (!Number.isInteger(priceCents) || priceCents < 0) throw DomainError.invalid(`rate card row ${i + 1}: invalid priceCents`);
    rows.push({ serviceId, zone, minGrams, maxGrams, priceCents });
  }
  return rows;
}

function splitCsvLine(line: string): string[] {
  const out: string[] = [];
  let cur = "";
  let inQuote = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (inQuote) {
      if (ch === '"' && line[i + 1] === '"') { cur += '"'; i++; }
      else if (ch === '"') inQuote = false;
      else cur += ch;
    } else {
      if (ch === '"') inQuote = true;
      else if (ch === ",") { out.push(cur); cur = ""; }
      else cur += ch;
    }
  }
  out.push(cur);
  return out;
}

export function lookupRate(rows: readonly RateCardRow[], serviceId: string, zone: ZoneId, grams: number): number | undefined {
  const match = rows.find((r) => r.serviceId === serviceId && r.zone === zone && grams >= r.minGrams && grams <= r.maxGrams);
  return match?.priceCents;
}