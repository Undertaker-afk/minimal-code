import { fold } from "../util/text";

/** Small English + German stop word list; product names are short, so keep it conservative. */
const STOP_WORDS = new Set([
  "a", "an", "and", "the", "of", "for", "with", "in", "on", "to", "or", "by",
  "der", "die", "das", "und", "mit", "fur", "von", "ein", "eine", "im", "zu", "oder",
]);

/** Light suffix stripping so "mugs"/"mug" and "teas"/"tea" meet in the index. */
export function stem(word: string): string {
  if (word.length <= 3 || /\d/.test(word)) return word;
  if (word.endsWith("ies") && word.length > 4) return `${word.slice(0, -3)}y`;
  if (/(ss|sh|ch|x)es$/.test(word)) return word.slice(0, -2);
  if (word.endsWith("ing") && word.length > 5) return word.slice(0, -3);
  if (word.endsWith("s") && !/(ss|us|is)$/.test(word)) return word.slice(0, -1);
  return word;
}

/** Splits free text into raw folded words (no stop word removal, no stemming). */
export function words(text: string): string[] {
  return fold(text).split(/[^a-z0-9]+/).filter(Boolean);
}

/** Index/query tokens: folded, stop words removed, stemmed. */
export function tokenize(text: string): string[] {
  return words(text).filter((w) => !STOP_WORDS.has(w)).map(stem);
}
