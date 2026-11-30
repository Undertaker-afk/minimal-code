import { describe, expect, test } from "bun:test";
import { createDeps } from "../../src/server";
import { createPlatform } from "../../src/platform/platform";
import { ManualClock } from "../../src/util/clock";
import { PlanStore } from "../../src/subscriptions/plan";
import { SubscriptionService } from "../../src/subscriptions/service";

function setup() {
  const clock = new ManualClock("2026-01-05T09:00:00Z");
  const platform = createPlatform(createDeps(), { clock });
  const plans = new PlanStore(platform);
  const service = new SubscriptionService(plans, platform);
  return { clock, platform, plans, service };
}

describe("subscriptions", () => {
  test("create plan and subscribe", () => {
    const { service } = setup();
    const plan = service.createPlan({ code: "basic", name: "Basic", price: 999, interval: "monthly" });
    expect(plan.id).toMatch(/^plan_/);
    expect(plan.active).toBe(true);
    const sub = service.subscribe({ customerId: "cus_1", planId: plan.id });
    expect(sub.id).toMatch(/^sub_/);
    expect(sub.status).toBe("active");
    expect(sub.unitPrice).toBe(999);
  });

  test("subscribe with trial sets trialing status", () => {
    const { service } = setup();
    const plan = service.createPlan({ code: "pro", name: "Pro", price: 1999, interval: "monthly", trialDays: 14 });
    const sub = service.subscribe({ customerId: "cus_1", planId: plan.id, trial: true });
    expect(sub.status).toBe("trialing");
    expect(sub.trialEnd).toBeDefined();
  });

  test("pause and resume subscription", () => {
    const { service } = setup();
    const plan = service.createPlan({ code: "basic", name: "Basic", price: 999, interval: "monthly" });
    const sub = service.subscribe({ customerId: "cus_1", planId: plan.id });
    const paused = service.pause(sub.id);
    expect(paused.status).toBe("paused");
    const resumed = service.resume(sub.id);
    expect(resumed.status).toBe("active");
  });

  test("cancel at period end keeps status until renewed", () => {
    const { service } = setup();
    const plan = service.createPlan({ code: "basic", name: "Basic", price: 999, interval: "monthly" });
    const sub = service.subscribe({ customerId: "cus_1", planId: plan.id });
    const canceled = service.cancel(sub.id, true);
    expect(canceled.cancelAtPeriodEnd).toBe(true);
    expect(canceled.status).toBe("active");
  });

  test("change plan updates price", () => {
    const { service } = setup();
    const p1 = service.createPlan({ code: "basic", name: "Basic", price: 999, interval: "monthly" });
    const p2 = service.createPlan({ code: "pro", name: "Pro", price: 1999, interval: "monthly" });
    const sub = service.subscribe({ customerId: "cus_1", planId: p1.id });
    const changed = service.changePlan(sub.id, p2.id);
    expect(changed.planId).toBe(p2.id);
    expect(changed.unitPrice).toBe(1999);
  });

  test("renew creates invoice and advances period", () => {
    const { service } = setup();
    const plan = service.createPlan({ code: "basic", name: "Basic", price: 1000, interval: "monthly" });
    const sub = service.subscribe({ customerId: "cus_1", planId: plan.id });
    const { subscription, invoice } = service.renew(sub.id);
    expect(invoice.total).toBe(1000);
    expect(invoice.status).toBe("paid");
    expect(subscription.currentPeriodStart).toBe(sub.currentPeriodEnd);
    expect(service.listInvoices(sub.id)).toHaveLength(1);
  });

  test("list plans and by customer", () => {
    const { service } = setup();
    const plan = service.createPlan({ code: "basic", name: "Basic", price: 999, interval: "monthly" });
    service.subscribe({ customerId: "cus_1", planId: plan.id });
    service.subscribe({ customerId: "cus_1", planId: plan.id });
    expect(service.listPlans()).toHaveLength(1);
    expect(service.listByCustomer("cus_1")).toHaveLength(2);
  });
});
