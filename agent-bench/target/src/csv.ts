import { toCents, type Cents } from "./money";

export interface Product {
  sku: string;
  name: string;
  category: string;
  price: Cents;
  tags: string[];
}

/**
 * Split one CSV line into fields.
 * TODO: quoted fields ("a, b") are not supported yet.
 */
export function splitLine(line: string): string[] {
  return line.split(",").map((f) => f.trim());
}

/**
 * Parse a product CSV with header `sku,name,category,price,tags`.
 * `price` is in euros (e.g. 12.5), `tags` is a `|`-separated list.
 */
export function parseProducts(csv: string): Product[] {
  const lines = csv.split(/\r?\n/).filter((l) => l.trim() !== "");
  if (lines.length === 0) return [];
  const header = splitLine(lines[0]);
  const idx = (name: string) => {
    const i = header.indexOf(name);
    if (i === -1) throw new Error(`missing column: ${name}`);
    return i;
  };
  const iSku = idx("sku"), iName = idx("name"), iCat = idx("category"), iPrice = idx("price"), iTags = idx("tags");
  return lines.slice(1).map((line, n) => {
    const f = splitLine(line);
    const price = Number(f[iPrice]);
    if (!Number.isFinite(price) || price < 0) throw new Error(`line ${n + 2}: invalid price "${f[iPrice]}"`);
    return {
      sku: f[iSku],
      name: f[iName],
      category: f[iCat],
      price: toCents(price),
      tags: f[iTags] ? f[iTags].split("|").filter(Boolean) : [],
    };
  });
}
