/** Lowercase ASCII slug: "Gooseneck Kettle 1.2L" -> "gooseneck-kettle-1-2l". */
export function slugify(input: string): string {
  return input
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/** Remove diacritics and lowercase, for comparisons. */
export function fold(input: string): string {
  return input.normalize("NFKD").replace(/[̀-ͯ]/g, "").toLowerCase();
}

export function truncate(input: string, max: number): string {
  return input.length <= max ? input : `${input.slice(0, Math.max(0, max - 1))}…`;
}

/** Masks all but the last `visible` characters: "4242424242424242" -> "••••••••••••4242". */
export function mask(input: string, visible = 4): string {
  return "•".repeat(Math.max(0, input.length - visible)) + input.slice(-visible);
}
