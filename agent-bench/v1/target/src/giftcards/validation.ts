import { DomainError } from "../util/result";
import { assertCents, type Cents } from "../money";
import type { GiftCard, IssueGiftCardInput, RedeemGiftCardInput, AdjustGiftCardInput, TransferGiftCardInput } from "./types";

export interface ValidationIssue {
  path: string;
  message: string;
  code: string;
}

export class GiftCardValidationError extends Error {
  readonly issues: ValidationIssue[];
  constructor(issues: ValidationIssue[]) {
    super(`gift card validation failed: ${issues.map((i) => `${i.path} ${i.message}`).join("; ")}`);
    this.name = "GiftCardValidationError";
    this.issues = issues;
  }
}

export function validateIssueInput(input: IssueGiftCardInput): ValidationIssue[] {
  const issues: ValidationIssue[] = [];
  if (!Number.isInteger(input.amount)) {
    issues.push({ path: "amount", message: "must be an integer", code: "invalid_type" });
  } else if (input.amount < 500) {
    issues.push({ path: "amount", message: "must be >= 500", code: "too_small" });
  } else if (input.amount > 200_000) {
    issues.push({ path: "amount", message: "must be <= 200000", code: "too_large" });
  }
  if (input.purchaserEmail !== undefined && !isEmail(input.purchaserEmail)) {
    issues.push({ path: "purchaserEmail", message: "must be a valid email", code: "invalid_email" });
  }
  if (input.recipientEmail !== undefined && !isEmail(input.recipientEmail)) {
    issues.push({ path: "recipientEmail", message: "must be a valid email", code: "invalid_email" });
  }
  if (input.note !== undefined && input.note.length > 280) {
    issues.push({ path: "note", message: "must be <= 280 chars", code: "too_long" });
  }
  if (input.expiresAt !== undefined && Number.isNaN(new Date(input.expiresAt).getTime())) {
    issues.push({ path: "expiresAt", message: "must be a valid ISO timestamp", code: "invalid_date" });
  }
  return issues;
}

export function assertIssueInput(input: IssueGiftCardInput): void {
  const issues = validateIssueInput(input);
  if (issues.length > 0) throw new GiftCardValidationError(issues);
}

export function validateRedeemInput(input: RedeemGiftCardInput): ValidationIssue[] {
  const issues: ValidationIssue[] = [];
  if (typeof input.code !== "string" || input.code.trim().length === 0) {
    issues.push({ path: "code", message: "is required", code: "required" });
  }
  if (!Number.isInteger(input.amount) || input.amount <= 0) {
    issues.push({ path: "amount", message: "must be a positive integer", code: "invalid_amount" });
  }
  return issues;
}

export function validateAdjustInput(input: AdjustGiftCardInput): ValidationIssue[] {
  const issues: ValidationIssue[] = [];
  if (!Number.isInteger(input.amount)) {
    issues.push({ path: "amount", message: "must be an integer", code: "invalid_type" });
  } else if (input.amount === 0) {
    issues.push({ path: "amount", message: "must be non-zero", code: "zero" });
  }
  return issues;
}

export function validateTransferInput(input: TransferGiftCardInput): ValidationIssue[] {
  const issues: ValidationIssue[] = [];
  if (!input.fromCardId?.trim()) issues.push({ path: "fromCardId", message: "is required", code: "required" });
  if (!input.toCode?.trim()) issues.push({ path: "toCode", message: "is required", code: "required" });
  if (!Number.isInteger(input.amount) || input.amount <= 0) {
    issues.push({ path: "amount", message: "must be a positive integer", code: "invalid_amount" });
  }
  return issues;
}

export function canRedeem(card: GiftCard, amount: Cents, at: string): { ok: boolean; reason?: string } {
  if (card.status === "voided") return { ok: false, reason: "card is voided" };
  if (card.status === "expired") return { ok: false, reason: "card is expired" };
  if (card.expiresAt && at >= card.expiresAt) return { ok: false, reason: "card is expired" };
  if (card.balance <= 0) return { ok: false, reason: "no remaining balance" };
  if (amount > card.balance) return { ok: false, reason: "amount exceeds balance" };
  if (amount <= 0) return { ok: false, reason: "amount must be positive" };
  return { ok: true };
}

export function isEmail(value: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(value.trim());
}

export function normalizeEmail(value?: string): string | undefined {
  if (typeof value !== "string") return undefined;
  const t = value.trim().toLowerCase();
  return t.length ? t : undefined;
}

export function sanitizeNote(value?: string, maxLen = 280): string | undefined {
  if (typeof value !== "string") return undefined;
  const t = value.trim();
  if (!t) return undefined;
  return t.slice(0, maxLen);
}
