import { DomainError } from "../util/result";
import { mask } from "../util/text";
import type { CardInput } from "./types";

export type CardBrand = "visa" | "mastercard" | "amex" | "unknown";

export function luhnValid(digits: string): boolean {
  if (!/^\d{12,19}$/.test(digits)) return false;
  let sum = 0;
  for (let i = 0; i < digits.length; i++) {
    let d = Number(digits[digits.length - 1 - i]);
    if (i % 2 === 1) {
      d *= 2;
      if (d > 9) d -= 9;
    }
    sum += d;
  }
  return sum % 10 === 0;
}

export function cardBrand(digits: string): CardBrand {
  if (/^4/.test(digits)) return "visa";
  if (/^(5[1-5]|2[2-7])/.test(digits)) return "mastercard";
  if (/^3[47]/.test(digits)) return "amex";
  return "unknown";
}

/** A card is valid through the last day of its expiry month. */
export function isExpired(expMonth: number, expYear: number, now: Date): boolean {
  const year = expYear < 100 ? 2000 + expYear : expYear;
  return Date.UTC(year, expMonth, 1) <= now.getTime();
}

export interface CheckedCard {
  digits: string;
  brand: CardBrand;
  last4: string;
  masked: string;
}

/** Validates card details; throws DomainError("invalid") for malformed input. */
export function checkCard(card: CardInput): CheckedCard {
  const digits = card.number.replace(/[\s-]/g, "");
  if (!luhnValid(digits)) throw DomainError.invalid("card number is invalid", [{ path: "card.number", message: "fails checksum" }]);
  const brand = cardBrand(digits);
  const cvcLength = brand === "amex" ? 4 : 3;
  if (!new RegExp(`^\\d{${cvcLength}}$`).test(card.cvc)) throw DomainError.invalid("card cvc is invalid", [{ path: "card.cvc", message: `must be ${cvcLength} digits` }]);
  return { digits, brand, last4: digits.slice(-4), masked: mask(digits) };
}
