import { randomBytes } from "node:crypto";

/** Sequential, prefixed ids (`cus_1`, `cus_2`, ...). Deterministic, so tests can assert on them. */
export class IdSequence {
  private next = 1;
  constructor(private readonly prefix: string) {}

  take(): string {
    return `${this.prefix}_${this.next++}`;
  }
}

/** Random url-safe token, e.g. for sessions and webhook secrets. */
export function randomToken(bytes = 24): string {
  return randomBytes(bytes).toString("base64url");
}

/** Short human-friendly code without ambiguous characters (no 0/O, 1/I). */
export function humanCode(length = 8, random: () => number = Math.random): string {
  const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  let out = "";
  for (let i = 0; i < length; i++) out += alphabet[Math.floor(random() * alphabet.length)];
  return out;
}
