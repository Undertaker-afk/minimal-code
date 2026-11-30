import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import { nowIso, type Platform } from "../platform/platform";
import type { CreatePlanInput, Plan } from "./types";

export class PlanStore {
  private readonly plans = new Map<string, Plan>();
  private readonly ids = new IdSequence("plan");

  constructor(private readonly platform: Platform) {}

  create(input: CreatePlanInput): Plan {
    const code = input.code.trim().toLowerCase();
    if (!/^[a-z0-9][a-z0-9_-]{1,63}$/.test(code)) {
      throw DomainError.invalid("plan code must be 2-64 chars of [a-z0-9_-]");
    }
    if (input.price <= 0) {
      throw DomainError.invalid("plan price must be greater than 0");
    }
    const price = assertCents(input.price);
    for (const p of this.plans.values()) {
      if (p.code === code) throw DomainError.conflict(`plan code '${code}' already exists`);
    }
    const plan: Plan = {
      id: this.ids.take(),
      code,
      name: input.name,
      price,
      currency: "EUR",
      interval: input.interval,
      active: input.active ?? true,
      trialDays: input.trialDays ?? 0,
      createdAt: nowIso(this.platform),
      updatedAt: nowIso(this.platform),
    };
    if (input.description) plan.description = input.description;
    this.plans.set(plan.id, plan);
    return { ...plan };
  }

  get(id: string): Plan | undefined {
    const p = this.plans.get(id);
    return p ? { ...p } : undefined;
  }

  require(id: string): Plan {
    const p = this.get(id);
    if (!p) throw DomainError.notFound("plan", id);
    return p;
  }

  list(activeOnly = false): Plan[] {
    let items = [...this.plans.values()];
    if (activeOnly) items = items.filter((p) => p.active);
    return items.map((p) => ({ ...p }));
  }

  update(id: string, patch: Partial<Pick<Plan, "name" | "description" | "active" | "price" | "trialDays">>): Plan {
    const current = this.require(id);
    const next: Plan = {
      ...current,
      name: patch.name ?? current.name,
      description: patch.description ?? current.description,
      active: patch.active ?? current.active,
      price: patch.price ?? current.price,
      trialDays: patch.trialDays ?? current.trialDays,
      updatedAt: nowIso(this.platform),
    };
    this.plans.set(id, next);
    return { ...next };
  }
}
