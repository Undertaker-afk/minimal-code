import { DomainError } from "../util/result";
import type { IntentStatus } from "./types";

const TRANSITIONS: Record<IntentStatus, readonly IntentStatus[]> = {
  requires_confirmation: ["processing", "canceled"],
  processing: ["succeeded", "failed"],
  succeeded: ["partially_refunded", "refunded"],
  partially_refunded: ["partially_refunded", "refunded"],
  failed: [],
  canceled: [],
  refunded: [],
};

export const canTransition = (from: IntentStatus, to: IntentStatus): boolean => TRANSITIONS[from].includes(to);

export function assertTransition(from: IntentStatus, to: IntentStatus): void {
  if (!canTransition(from, to)) throw DomainError.conflict(`payment cannot go from ${from} to ${to}`);
}

/** Money has been captured (and possibly partly returned). */
export const isPaid = (s: IntentStatus): boolean => s === "succeeded" || s === "partially_refunded" || s === "refunded";
