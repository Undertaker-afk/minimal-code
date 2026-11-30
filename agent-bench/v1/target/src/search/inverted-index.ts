import { allowedTypos, editDistance } from "./typo";

export type Field = "name" | "category" | "tags" | "description";
export const FIELDS: Field[] = ["name", "category", "tags", "description"];

export type MatchKind = "exact" | "prefix" | "typo";

export interface Expansion {
  term: string;
  kind: MatchKind;
}

/** term -> docId -> per-field term frequency. */
type Postings = Map<string, Map<string, Partial<Record<Field, number>>>>;

export class InvertedIndex {
  private postings: Postings = new Map();
  private lengths = new Map<string, Record<Field, number>>();
  private totals: Record<Field, number> = { name: 0, category: 0, tags: 0, description: 0 };

  add(docId: string, fields: Record<Field, string[]>): void {
    const lens = { name: 0, category: 0, tags: 0, description: 0 };
    for (const field of FIELDS) {
      for (const term of fields[field]) {
        let docs = this.postings.get(term);
        if (!docs) this.postings.set(term, (docs = new Map()));
        const tf = docs.get(docId) ?? {};
        tf[field] = (tf[field] ?? 0) + 1;
        docs.set(docId, tf);
      }
      lens[field] = fields[field].length;
      this.totals[field] += lens[field];
    }
    this.lengths.set(docId, lens);
  }

  get docCount(): number {
    return this.lengths.size;
  }

  docs(term: string): Map<string, Partial<Record<Field, number>>> {
    return this.postings.get(term) ?? new Map();
  }

  fieldLength(docId: string, field: Field): number {
    return this.lengths.get(docId)?.[field] ?? 0;
  }

  avgFieldLength(field: Field): number {
    return this.docCount ? this.totals[field] / this.docCount : 0;
  }

  /**
   * Index terms a query term may stand for. Exact hits win; prefix matches are offered for
   * terms of 2+ characters; typo matches only when nothing exact or prefix-wise exists.
   */
  expand(term: string): Expansion[] {
    const out: Expansion[] = [];
    if (this.postings.has(term)) out.push({ term, kind: "exact" });
    if (term.length >= 2) {
      for (const t of this.postings.keys()) if (t !== term && t.startsWith(term)) out.push({ term: t, kind: "prefix" });
    }
    if (out.length) return out;
    const max = allowedTypos(term);
    if (max === 0) return out;
    for (const t of this.postings.keys()) if (editDistance(term, t, max) <= max) out.push({ term: t, kind: "typo" });
    return out;
  }
}
