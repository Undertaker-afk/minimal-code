import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import { nowIso, type Platform } from "../platform/platform";
import type { Plan, Subscription, SubscriptionInvoice } from "./types";
import { PlanStore } from "./plan";

export interface CreateSubscriptionInput {
  customerId: string;
  planId: string;
  quantity?: number;
  startAt?: string;
  trial?: boolean;
}

export class SubscriptionService {
  private readonly subscriptions = new Map<string, Subscription>();
  private readonly invoices: SubscriptionInvoice[] = [];
  private readonly ids = new IdSequence("sub");
  private readonly invoiceIds = new IdSequence("sinv");

  constructor(
    private readonly plans: PlanStore,
    private readonly platform: Platform,
  ) {}

  subscribe(input: CreateSubscriptionInput): Subscription {
    const plan = this.plans.require(input.planId);
    if (!plan.active) throw DomainError.conflict("plan is not active");
    const quantity = Math.max(1, Math.trunc(input.quantity ?? 1));
    const startAt = input.startAt ? new Date(input.startAt).toISOString() : nowIso(this.platform);
    const trialDays = input.trial ? Math.max(0, plan.trialDays) : 0;
    const trialEnd = trialDays > 0 ? addDays(startAt, trialDays) : undefined;
    const periodStart = startAt;
    const periodEnd = addInterval(periodStart, plan.interval);
    const sub: Subscription = {
      id: this.ids.take(),
      customerId: input.customerId,
      planId: plan.id,
      status: trialDays > 0 ? "trialing" : "active",
      quantity,
      unitPrice: plan.price,
      currency: "EUR",
      currentPeriodStart: periodStart,
      currentPeriodEnd: periodEnd,
      trialEnd,
      cancelAtPeriodEnd: false,
      createdAt: startAt,
      updatedAt: startAt,
      nextBillingAt: trialEnd ?? periodEnd,
    };
    this.subscriptions.set(sub.id, sub);
    return structuredClone(sub);
  }

  get(id: string): Subscription {
    const sub = this.subscriptions.get(id);
    if (!sub) throw DomainError.notFound("subscription", id);
    return structuredClone(sub);
  }

  listByCustomer(customerId: string): Subscription[] {
    return [...this.subscriptions.values()]
      .filter((s) => s.customerId === customerId)
      .map((s) => structuredClone(s));
  }

  cancel(id: string, atPeriodEnd = true): Subscription {
    const sub = this.require(id);
    if (sub.status === "canceled") return structuredClone(sub);
    const at = nowIso(this.platform);
    const next: Subscription = {
      ...sub,
      cancelAtPeriodEnd: atPeriodEnd,
      status: atPeriodEnd ? sub.status : "canceled",
      canceledAt: atPeriodEnd ? sub.canceledAt : at,
      updatedAt: at,
    };
    this.subscriptions.set(id, next);
    return structuredClone(next);
  }

  pause(id: string): Subscription {
    const sub = this.require(id);
    if (sub.status === "canceled") throw DomainError.conflict("canceled subscriptions cannot be paused");
    if (sub.status === "paused") return structuredClone(sub);
    const at = nowIso(this.platform);
    const next: Subscription = { ...sub, status: "paused", pausedAt: at, updatedAt: at };
    this.subscriptions.set(id, next);
    return structuredClone(next);
  }

  resume(id: string): Subscription {
    const sub = this.require(id);
    if (sub.status !== "paused") throw DomainError.conflict("only paused subscriptions can be resumed");
    const at = nowIso(this.platform);
    const next: Subscription = { ...sub, status: "active", pausedAt: undefined, updatedAt: at };
    this.subscriptions.set(id, next);
    return structuredClone(next);
  }

  changePlan(id: string, planId: string): Subscription {
    const sub = this.require(id);
    if (sub.status === "canceled") throw DomainError.conflict("canceled subscriptions cannot change plan");
    const plan = this.plans.require(planId);
    if (!plan.active) throw DomainError.conflict("plan is not active");
    const at = nowIso(this.platform);
    const next: Subscription = {
      ...sub,
      planId: plan.id,
      unitPrice: plan.price,
      updatedAt: at,
    };
    this.subscriptions.set(id, next);
    return structuredClone(next);
  }

  renew(id: string): { subscription: Subscription; invoice: SubscriptionInvoice } {
    const sub = this.require(id);
    if (sub.status === "canceled" || sub.status === "paused") {
      throw DomainError.conflict(`subscription in status '${sub.status}' cannot be renewed`);
    }
    const plan = this.plans.require(sub.planId);
    const periodStart = sub.currentPeriodEnd;
    const periodEnd = addInterval(periodStart, plan.interval);
    const at = nowIso(this.platform);

    const lineTotal = assertCents(sub.unitPrice * sub.quantity, "line total");
    const invoice: SubscriptionInvoice = {
      id: this.invoiceIds.take(),
      subscriptionId: sub.id,
      customerId: sub.customerId,
      periodStart,
      periodEnd,
      lines: [
        {
          description: `${plan.name} (${plan.interval})`,
          quantity: sub.quantity,
          unitPrice: sub.unitPrice,
          amount: lineTotal,
        },
      ],
      subtotal: lineTotal,
      tax: 0,
      total: lineTotal,
      status: "paid",
      issuedAt: at,
      paidAt: at,
    };
    this.invoices.push(invoice);

    const nextStatus: Subscription["status"] =
      sub.cancelAtPeriodEnd ? "canceled" : sub.status === "trialing" && sub.trialEnd && sub.trialEnd <= periodStart ? "active" : sub.status;
    const next: Subscription = {
      ...sub,
      status: nextStatus,
      currentPeriodStart: periodStart,
      currentPeriodEnd: periodEnd,
      nextBillingAt: nextStatus === "canceled" ? periodEnd : periodEnd,
      canceledAt: nextStatus === "canceled" ? at : sub.canceledAt,
      updatedAt: at,
    };
    this.subscriptions.set(id, next);
    return { subscription: structuredClone(next), invoice: structuredClone(invoice) };
  }

  listInvoices(subscriptionId: string): SubscriptionInvoice[] {
    this.require(subscriptionId);
    return this.invoices.filter((i) => i.subscriptionId === subscriptionId).map((i) => structuredClone(i));
  }

  listPlans(activeOnly = false): Plan[] {
    return this.plans.list(activeOnly);
  }

  createPlan(input: {
    code: string;
    name: string;
    description?: string;
    price: Cents;
    interval: Plan["interval"];
    trialDays?: number;
    active?: boolean;
  }): Plan {
    return this.plans.create(input);
  }

  getPlan(id: string): Plan {
    return this.plans.require(id);
  }

  private require(id: string): Subscription {
    const sub = this.subscriptions.get(id);
    if (!sub) throw DomainError.notFound("subscription", id);
    return sub;
  }
}

function addDays(iso: string, days: number): string {
  const d = new Date(iso);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString();
}

function addInterval(iso: string, interval: Plan["interval"]): string {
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
  }
  return d.toISOString();
}
