import { DomainError } from "../util/result";
import type { BillingInterval, Plan, Subscription } from "./types";

export interface BillingPeriod {
  start: string;
  end: string;
  interval: BillingInterval;
}

export function addInterval(iso: string, interval: BillingInterval): string {
  const d = new Date(iso);
  switch (interval) {
    case "weekly":
      d.setUTCDate(d.getUTCDate() + 7);
      break;
    case "monthly":
      d.setUTCMonth(d.getUTCMonth() + 1);
      break;
    case "quarterly":
      d.setUTCMonth(d.getUTCMonth() + 3);
      break;
    case "yearly":
      d.setUTCFullYear(d.getUTCFullYear() + 1);
      break;
    default:
      throw DomainError.invalid(`unknown interval: ${interval as string}`);
  }
  return d.toISOString();
}

export function subtractInterval(iso: string, interval: BillingInterval): string {
  const d = new Date(iso);
  switch (interval) {
    case "weekly":
      d.setUTCDate(d.getUTCDate() - 7);
      break;
    case "monthly":
      d.setUTCMonth(d.getUTCMonth() - 1);
      break;
    case "quarterly":
      d.setUTCMonth(d.getUTCMonth() - 3);
      break;
    case "yearly":
      d.setUTCFullYear(d.getUTCFullYear() - 1);
      break;
  }
  return d.toISOString();
}

export function currentPeriod(start: string, interval: BillingInterval, at: string): BillingPeriod {
  let s = start;
  let e = addInterval(s, interval);
  let guard = 0;
  while (at >= e && guard < 1000) {
    s = e;
    e = addInterval(s, interval);
    guard++;
  }
  return { start: s, end: e, interval };
}

export function nextPeriods(start: string, interval: BillingInterval, count: number): BillingPeriod[] {
  const out: BillingPeriod[] = [];
  let s = start;
  for (let i = 0; i < count; i++) {
    const e = addInterval(s, interval);
    out.push({ start: s, end: e, interval });
    s = e;
  }
  return out;
}

export function periodsBetween(start: string, interval: BillingInterval, until: string, max = 100): BillingPeriod[] {
  const out: BillingPeriod[] = [];
  let s = start;
  let guard = 0;
  while (s < until && guard < max) {
    const e = addInterval(s, interval);
    out.push({ start: s, end: e, interval });
    s = e;
    guard++;
  }
  return out;
}

export function periodContains(period: BillingPeriod, at: string): boolean {
  return at >= period.start && at < period.end;
}

export function renewalDue(sub: Subscription, at: string): boolean {
  if (sub.status === "canceled") return false;
  return at >= sub.currentPeriodEnd;
}

export function trialEnd(startAt: string, trialDays: number): string {
  const d = new Date(startAt);
  d.setUTCDate(d.getUTCDate() + trialDays);
  return d.toISOString();
}

export function isTrialing(sub: Subscription, at: string): boolean {
  return sub.status === "trialing" && sub.trialEnd !== undefined && at < sub.trialEnd;
}
