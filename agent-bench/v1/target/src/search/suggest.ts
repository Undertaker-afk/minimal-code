import type { Product } from "../csv";
import { uniq } from "../util/collections";
import { words } from "./tokenizer";

export interface Suggestion {
  text: string;
  sku?: string;
}

/**
 * Autocomplete: products whose name starts with the typed prefix rank first, then products
 * with a word starting with it, then matching categories and tags.
 */
export function suggest(products: Product[], prefix: string, limit = 8): Suggestion[] {
  const typed = words(prefix);
  if (typed.length === 0) return [];
  const phrase = typed.join(" ");
  const last = typed[typed.length - 1];
  const head = typed.slice(0, -1);
  const matchesWords = (text: string) => {
    const w = words(text);
    return head.every((h) => w.includes(h)) && w.some((x) => x.startsWith(last));
  };
  const leading: Suggestion[] = [];
  const inner: Suggestion[] = [];
  for (const p of products) {
    if (words(p.name).join(" ").startsWith(phrase)) leading.push({ text: p.name, sku: p.sku });
    else if (matchesWords(p.name)) inner.push({ text: p.name, sku: p.sku });
  }
  const byText = (a: Suggestion, b: Suggestion) => a.text.localeCompare(b.text);
  const terms = uniq(products.flatMap((p) => [p.category, ...p.tags]))
    .filter((t) => words(t).join(" ").startsWith(phrase))
    .sort()
    .map((text) => ({ text }));
  return [...leading.sort(byText), ...inner.sort(byText), ...terms].slice(0, limit);
}
