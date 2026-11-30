import { DomainError } from "../util/result";
import { nowIso, type Platform } from "../platform/platform";
import type { GiftCard } from "./types";

export interface ExpiryPolicy {
  defaultTtlDays: number | null;
  maxTtlDays: number | null;
  allowNoExpiry: boolean;
}

export const DEFAULT_EXPIRY_POLICY: ExpiryPolicy = {
  defaultTtlDays: 365,
  maxTtlDays: 365 * 5,
  allowNoExpiry: true,
};

export function isExpired(card: GiftCard, at: string): boolean {
  return card.status === "expired" || (card.expiresAt !== undefined && at >= card.expiresAt);
}

export function normalizeExpiryInput(
  input: string | undefined,
  policy: ExpiryPolicy,
  platform: Pick<Platform, "clock">,
): string | undefined {
  if (input === undefined || input === "") {
    if (!policy.allowNoExpiry) {
      if (policy.defaultTtlDays === null) {
        throw DomainError.invalid("expiry is required");
      }
      return addDays(nowIso(platform as Platform), policy.defaultTtlDays);
    }
    if (policy.defaultTtlDays === null) return undefined;
    return addDays(nowIso(platform as Platform), policy.defaultTtlDays);
  }

  const d = new Date(input);
  if (Number.isNaN(d.getTime())) {
    throw DomainError.invalid("expiresAt must be a valid ISO timestamp");
  }
  const now = platform.clock.now();
  if (d.getTime() <= now.getTime()) {
    throw DomainError.invalid("expiresAt must be in the future");
  }
  if (policy.maxTtlDays !== null) {
    const max = addDays(now.toISOString(), policy.maxTtlDays);
    if (d.toISOString() > max) {
      throw DomainError.invalid(`expiresAt exceeds maximum TTL of ${policy.maxTtlDays} days`);
    }
  }
  return d.toISOString();
}

export function addDays(iso: string, days: number): string {
  const d = new Date(iso);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString();
}

export function daysUntilExpiry(card: GiftCard, at: string): number | null {
  if (!card.expiresAt) return null;
  const nowMs = new Date(at).getTime();
  const expMs = new Date(card.expiresAt).getTime();
  const diff = expMs - nowMs;
  return Math.ceil(diff / 86_400_000);
}

export function isExpiringSoon(card: GiftCard, at: string, withinDays = 30): boolean {
  const days = daysUntilExpiry(card, at);
  return days !== null && days >= 0 && days <= withinDays;
}
