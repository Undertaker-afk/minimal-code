import type { Cents } from "../money";

export type SubscriptionStatus = "active" | "paused" | "canceled" | "past_due" | "trialing";
export type BillingInterval = "weekly" | "monthly" | "quarterly" | "yearly";

export interface Plan {
  id: string;
  code: string;
  name: string;
  description?: string;
  price: Cents;
  currency: "EUR";
  interval: BillingInterval;
  trialDays: number;
  active: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface Subscription {
  id: string;
  customerId: string;
  planId: string;
  status: SubscriptionStatus;
  quantity: number;
  unitPrice: Cents;
  currency: "EUR";
  currentPeriodStart: string;
  currentPeriodEnd: string;
  trialEnd?: string;
  cancelAtPeriodEnd: boolean;
  canceledAt?: string;
  pausedAt?: string;
  createdAt: string;
  updatedAt: string;
  nextBillingAt: string;
}

export interface InvoiceLine {
  description: string;
  quantity: number;
  unitPrice: Cents;
  amount: Cents;
}

export interface SubscriptionInvoice {
  id: string;
  subscriptionId: string;
  customerId: string;
  periodStart: string;
  periodEnd: string;
  lines: InvoiceLine[];
  subtotal: Cents;
  tax: Cents;
  total: Cents;
  status: "draft" | "open" | "paid" | "void";
  issuedAt: string;
  paidAt?: string;
}

export interface CreatePlanInput {
  code: string;
  name: string;
  description?: string;
  price: Cents;
  interval: BillingInterval;
  trialDays?: number;
  active?: boolean;
}

export interface SubscribeInput {
  customerId: string;
  planId: string;
  quantity?: number;
  startAt?: string;
  trial?: boolean;
}

export interface ChangePlanInput {
  planId: string;
  prorate?: boolean;
  effectiveAt?: string;
}
