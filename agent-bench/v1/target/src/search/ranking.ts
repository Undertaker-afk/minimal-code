import { FIELDS, type Field, type InvertedIndex, type MatchKind } from "./inverted-index";

export const FIELD_BOOSTS: Record<Field, number> = { name: 3, tags: 2, category: 1.5, description: 1 };
const KIND_WEIGHT: Record<MatchKind, number> = { exact: 1, prefix: 0.6, typo: 0.4 };
const K1 = 1.2;
const B = 0.75;

/** BM25F: field-boosted, length-normalised term frequency fed through the BM25 saturation curve. */
export function scoreTerm(index: InvertedIndex, term: string, kind: MatchKind): Map<string, number> {
  const docs = index.docs(term);
  const n = index.docCount;
  const idf = Math.log(1 + (n - docs.size + 0.5) / (docs.size + 0.5));
  const scores = new Map<string, number>();
  for (const [docId, tfs] of docs) {
    let tf = 0;
    for (const field of FIELDS) {
      const raw = tfs[field];
      if (!raw) continue;
      const avg = index.avgFieldLength(field) || 1;
      tf += (FIELD_BOOSTS[field] * raw) / (1 - B + (B * index.fieldLength(docId, field)) / avg);
    }
    scores.set(docId, idf * ((tf * (K1 + 1)) / (tf + K1)) * KIND_WEIGHT[kind]);
  }
  return scores;
}

/** Best score per document for one query term over all its expansions. */
export function scoreQueryTerm(index: InvertedIndex, expansions: { term: string; kind: MatchKind }[]): Map<string, number> {
  const best = new Map<string, number>();
  for (const e of expansions) {
    for (const [docId, s] of scoreTerm(index, e.term, e.kind)) best.set(docId, Math.max(best.get(docId) ?? 0, s));
  }
  return best;
}
