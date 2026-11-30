import { DomainError } from "../util/result";

export interface CutoffPolicy {
  zone: string;
  carrier: string;
  cutoffHourUtc: number;
  transitDays: number;
}

export const DEFAULT_POLICIES: readonly CutoffPolicy[] = [
  { zone: "domestic", carrier: "DHL", cutoffHourUtc: 16, transitDays: 1 },
  { zone: "domestic", carrier: "DPD", cutoffHourUtc: 15, transitDays: 1 },
  { zone: "eu1", carrier: "DPD", cutoffHourUtc: 14, transitDays: 3 },
  { zone: "eu1", carrier: "UPS", cutoffHourUtc: 15, transitDays: 2 },
  { zone: "eu2", carrier: "DPD", cutoffHourUtc: 13, transitDays: 5 },
  { zone: "non_eu", carrier: "UPS", cutoffHourUtc: 12, transitDays: 4 },
];

export function policyFor(zone: string, carrier: string): CutoffPolicy | undefined {
  return DEFAULT_POLICIES.find((p) => p.zone === zone && p.carrier === carrier.toUpperCase());
}

export function promisedDate(now: Date, policy: CutoffPolicy): string {
  const base = new Date(now);
  base.setUTCHours(0, 0, 0, 0);
  let startDay = 0;
  if (now.getUTCHours() >= policy.cutoffHourUtc) startDay = 1;
  const d = new Date(base.getTime() + (startDay + policy.transitDays) * 86_400_000);
  if (d.getUTCDay() === 0) d.setUTCDate(d.getUTCDate() + 1);
  return d.toISOString().slice(0, 10);
}

export function assertPromisedDateFeasible(now: Date, zone: string, carrier: string, promised: string): void {
  const pol = policyFor(zone, carrier);
  if (!pol) return; // unknown combo: don't block
  const earliest = promisedDate(now, pol);
  if (promised < earliest) {
    throw DomainError.invalid(`promised date ${promised} is before earliest feasible ${earliest}`, [
      { path: "promisedDate", message: `earliest feasible is ${earliest}` },
    ]);
  }
}