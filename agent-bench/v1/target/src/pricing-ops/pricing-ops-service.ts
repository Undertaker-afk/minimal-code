import { DomainError } from "../util/result";
import { IdSequence, humanCode } from "../util/ids";
import type { Cents } from "../money";
import type { Platform } from "../platform/platform";
import type { EventBus } from "../util/event-bus";
import type { ShopEvents } from "../platform/events";

/** Scheduled price change. */
export interface ScheduledPriceChange {
  id: string;
  sku: string;
  newPrice: Cents;
  effectiveAt: Date;
  expiresAt?: Date;
  reason: string;
  status: "pending" | "approved" | "rejected" | "applied";
  approvedAt?: Date;
  approvedBy?: string;
}

/** Price change approval. */
export interface PriceApproval {
  changeId: string;
  approved: boolean;
  reason?: string;
}

/** Competitor price snapshot. */
export interface CompetitorSnapshot {
  id: string;
  sku: string;
  competitor: string; // e.g. "amazon", "walmart"
  price: Cents;
  recordedAt: Date;
  sourceUrl?: string;
}

/** Pricing policy rule. */
export interface PricingPolicyRule {
  id: string;
  name: string;
  conditions: {
    minQty?: number;
    maxQty?: number;
    minAmount?: Cents;
    maxAmount?: Cents;
    category?: string;
    competitor?: string;
  };
  actions: {
    type: "percentage" | "fixed";
    value: Cents;
  };
  active: boolean;
}

/** Errors for the pricing-ops domain. */
export class PricingOpsError extends DomainError {
  constructor(kind: "invalid" | "not_found" | "conflict" | "unauthorized" | "forbidden" | "rate_limited" | "too_large" | "unprocessable", message: string, issues: { path: string; message: string }[] = []) {
    super(kind, message, issues);
  }
}

export class ScheduledPriceChangeNotFoundError extends PricingOpsError {
  constructor(id: string) {
    super("not_found", `scheduled price change not found: ${id}`);
  }
}

export class PriceApprovalNotFoundError extends PricingOpsError {
  constructor(id: string) {
    super("not_found", `price approval not found: ${id}`);
  }
}

export class PricingValidationError extends PricingOpsError {
  constructor(issues: { path: string; message: string }[]) {
    super("invalid", "pricing validation failed", issues);
  }
}

/** Service for scheduled price changes, approvals, and competitor price tracking. */
export class PricingOpsService {
  private priceChanges = new Map<string, ScheduledPriceChange>(); // id -> change
  private approvals = new Map<string, PriceApproval>(); // changeId -> approval status (simple)
  private competitorSnapshots = new Map<string, CompetitorSnapshot[]>(); // sku -> snapshots
  private policies = new Map<string, PricingPolicyRule>(); // ruleId -> rule
  private ids = new IdSequence("pch");

  /** Create a new scheduled price change (pending approval). */
  createPriceChange(input: {
    sku: string;
    newPrice: Cents;
    effectiveAt: Date;
    expiresAt?: Date;
    reason: string;
  }): ScheduledPriceChange {
    const id = this.ids.take();
    const change: ScheduledPriceChange = {
      id,
      sku: input.sku,
      newPrice: input.newPrice,
      effectiveAt: input.effectiveAt,
      expiresAt: input.expiresAt,
      reason: input.reason,
      status: "pending",
    };
    this.priceChanges.set(id, change);
    return change;
  }

  /** Get a scheduled price change by ID. */
  getPriceChange(id: string): ScheduledPriceChange | undefined {
    return this.priceChanges.get(id);
  }

  /** Get all pending price changes. */
  getPendingPriceChanges(): ScheduledPriceChange[] {
    return Array.from(this.priceChanges.values()).filter((c) => c.status === "pending");
  }

  /** Approve a scheduled price change. */
  approvePriceChange(changeId: string, approvedBy: string): ScheduledPriceChange {
    const change = this.priceChanges.get(changeId);
    if (!change) throw new ScheduledPriceChangeNotFoundError(changeId);
    change.status = "approved";
    change.approvedAt = new Date();
    change.approvedBy = approvedBy;
    // store simple approval
    this.approvals.set(changeId, { changeId: approvedBy + ":approved", approved: true });
    return change;
  }

  /** Reject a scheduled price change. */
  rejectPriceChange(changeId: string, reason?: string): ScheduledPriceChange {
    const change = this.priceChanges.get(changeId);
    if (!change) throw new ScheduledPriceChangeNotFoundError(changeId);
    change.status = "rejected";
    if (reason) change.reason = reason;
    return change;
  }

  /** Apply a scheduled price change (after approval). */
  applyPriceChange(changeId: string): ScheduledPriceChange {
    const change = this.priceChanges.get(changeId);
    if (!change) throw new ScheduledPriceChangeNotFoundError(changeId);
    if (change.status !== "approved") {
      throw new DomainError("invalid", `price change ${changeId} is not approved`);
    }
    change.status = "applied";
    return change;
  }

  /** Record a competitor price snapshot. */
  recordCompetitorSnapshot(input: {
    sku: string;
    competitor: string;
    price: Cents;
    sourceUrl?: string;
  }): CompetitorSnapshot {
    const id = humanCode(6, Math.random);
    const snapshot: CompetitorSnapshot = {
      id,
      sku: input.sku,
      competitor: input.competitor,
      price: input.price,
      recordedAt: new Date(),
      sourceUrl: input.sourceUrl,
    };
    const skuSnapshots = this.competitorSnapshots.get(input.sku) ?? [];
    skuSnapshots.push(snapshot);
    this.competitorSnapshots.set(input.sku, skuSnapshots);
    return snapshot;
  }

  /** Get competitor snapshots for a SKU. */
  getCompetitorSnapshots(sku: string): CompetitorSnapshot[] {
    return this.competitorSnapshots.get(sku) ?? [];
  }

  /** Set a pricing policy rule. */
  setPolicy(rule: PricingPolicyRule): string {
    const id = rule.id;
    this.policies.set(id, rule);
    return id;
  }

  /** Get a pricing policy rule. */
  getPolicy(ruleId: string): PricingPolicyRule | undefined {
    return this.policies.get(ruleId);
  }

  /** Get all active pricing policy rules. */
  getActivePolicies(): PricingPolicyRule[] {
    return Array.from(this.policies.values()).filter((r) => r.active);
  }

  /** Apply pricing policy to determine price adjustment. */
  applyPolicy(sku: string, basePrice: Cents, qty?: number, amount?: Cents): Cents {
    const policies = this.getActivePolicies();
    let price = basePrice;
    for (const policy of policies) {
      const conditions = policy.conditions;
      const actions = policy.actions;

      // check conditions
      let conditionMet = true;
      if (conditions.minQty !== undefined && (qty ?? 0) < conditions.minQty) conditionMet = false;
      if (conditions.maxQty !== undefined && (qty ?? 0) > conditions.maxQty) conditionMet = false;
      if (conditions.minAmount !== undefined && basePrice < conditions.minAmount) conditionMet = false;
      if (conditions.maxAmount !== undefined && basePrice > conditions.maxAmount) conditionMet = false;
      if (conditions.category !== undefined) {
        // SKU category check - simplified: we'd need catalog integration
        // skip for now
      }
      if (conditions.competitor !== undefined) {
        // competitor check - skip for now
      }

      if (conditionMet) {
        // apply action
        if (actions.type === "percentage") {
          price = Math.round(basePrice - (basePrice * actions.value) / 100);
        } else if (actions.type === "fixed") {
          price = Math.max(0, basePrice - actions.value);
        }
      }
    }
    return price;
  }

  /** Validate a price change input. */
  validatePriceChange(input: {
    sku: string;
    newPrice: Cents;
    effectiveAt: Date;
    expiresAt?: Date;
    reason: string;
  }): { ok: boolean; issues: { path: string; message: string }[] } {
    const issues: { path: string; message: string }[] = [];
    if (!input.sku || input.sku.length < 1) issues.push({ path: "sku", message: "sku is required" });
    if (!Number.isInteger(input.newPrice) || input.newPrice < 0) issues.push({ path: "newPrice", message: "newPrice must be a non-negative integer (cents)" });
    if (!input.effectiveAt) issues.push({ path: "effectiveAt", message: "effectiveAt is required" });
    if (input.expiresAt && input.expiresAt < input.effectiveAt) issues.push({ path: "expiresAt", message: "expiresAt must be after effectiveAt" });
    if (!input.reason || input.reason.length < 3) issues.push({ path: "reason", message: "reason must be at least 3 characters" });
    return { ok: issues.length === 0, issues };
  }
}