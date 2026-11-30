import { err, ok, type FieldIssue, type Result } from "../util/result";
import { array, boolean, int, literal, number, object, optional, refine, string, withDefault, type Schema } from "../util/schema";
import type { Action, Condition } from "./types";

const scheduleSchema = refine(
  object({
    startsAt: optional(refine(string(), (v) => (Number.isNaN(Date.parse(v)) ? "must be an ISO date" : undefined))),
    endsAt: optional(refine(string(), (v) => (Number.isNaN(Date.parse(v)) ? "must be an ISO date" : undefined))),
    weekdays: optional(array(int({ min: 0, max: 6 }), { max: 7 })),
    hours: optional(object({ from: int({ min: 0, max: 23 }), to: int({ min: 1, max: 24 }) })),
  }),
  (s) => (s.startsAt && s.endsAt && Date.parse(s.startsAt) >= Date.parse(s.endsAt) ? "endsAt must be after startsAt" : undefined),
);

const leafSchemas: Record<string, Schema<unknown>> = {
  min_subtotal: object({ amount: int({ min: 1 }) }),
  category_in_cart: object({ category: string({ min: 1 }) }),
  sku_qty: object({ sku: string({ min: 1 }), minQty: int({ min: 1 }) }),
  customer_segment: object({ segment: string({ min: 1 }) }),
  first_order: object({}),
  schedule: object({ schedule: scheduleSchema }),
};

const MAX_DEPTH = 5;

/** Recursive condition parser; nesting is bounded to keep evaluation cheap. */
function parseCondition(input: unknown, path: string, depth: number): Result<Condition, FieldIssue[]> {
  const at = (key: string) => (path ? `${path}.${key}` : key);
  if (typeof input !== "object" || input === null) return err([{ path: path || "(root)", message: "must be an object" }]);
  if (depth > MAX_DEPTH) return err([{ path, message: `nesting deeper than ${MAX_DEPTH}` }]);
  const raw = input as Record<string, unknown>;
  const type = String(raw.type);
  if (type === "all" || type === "any") {
    if (!Array.isArray(raw.conditions) || raw.conditions.length === 0) return err([{ path: at("conditions"), message: "must be a non-empty array" }]);
    const parsed = raw.conditions.map((c, i) => parseCondition(c, `${at("conditions")}[${i}]`, depth + 1));
    const conditions: Condition[] = [];
    const issues: FieldIssue[] = [];
    for (const r of parsed) {
      if (r.ok) conditions.push(r.value);
      else issues.push(...r.error);
    }
    return issues.length ? err(issues) : ok({ type, conditions });
  }
  if (type === "not") {
    const inner = parseCondition(raw.condition, at("condition"), depth + 1);
    return inner.ok ? ok({ type, condition: inner.value }) : inner;
  }
  const leaf = leafSchemas[type];
  if (!leaf) return err([{ path: at("type"), message: `unknown condition type: ${type}` }]);
  const r = leaf.parse(raw, path);
  return r.ok ? ok({ type, ...(r.value as object) } as Condition) : r;
}

export const conditionSchema: Schema<Condition> = { parse: (input, path = "") => parseCondition(input, path, 0) };

const actionSchema: Schema<Action> = {
  parse(input, path = "") {
    const type = (input as { type?: unknown } | null)?.type;
    const shapes: Record<string, Schema<unknown>> = {
      percent_off: object({ percent: number({ min: 0.01, max: 100 }), category: optional(string({ min: 1 })) }),
      amount_off: object({ amount: int({ min: 1 }) }),
      free_shipping: object({}),
    };
    const s = typeof type === "string" ? shapes[type] : undefined;
    if (!s) return err([{ path: path ? `${path}.type` : "type", message: "must be one of percent_off, amount_off, free_shipping" }]);
    const r = s.parse(input, path);
    return r.ok ? ok({ type, ...(r.value as object) } as Action) : r;
  },
};

export const promotionInputSchema = object({
  id: optional(string({ min: 2, max: 48, pattern: /^[a-z0-9-]+$/ })),
  title: string({ min: 1, max: 80 }),
  description: withDefault(string({ max: 240 }), ""),
  condition: optional(conditionSchema),
  action: actionSchema,
  schedule: optional(scheduleSchema),
  priority: withDefault(int({ min: 0, max: 1000 }), 0),
  stackable: withDefault(boolean(), false),
  active: withDefault(boolean(), true),
  requiresCoupon: withDefault(boolean(), false),
  limits: withDefault(object({ total: optional(int({ min: 1 })), perCustomer: optional(int({ min: 1 })) }), { total: undefined, perCustomer: undefined }),
});

export const couponBatchSchema = object({
  count: int({ min: 1, max: 1000 }),
  prefix: string({ min: 2, max: 12, pattern: /^[A-Za-z0-9]+$/ }),
});

export const activeSchema = object({ active: boolean() });

export const offersRequestSchema = object({
  lines: array(object({ sku: string({ min: 1 }), qty: int({ min: 1, max: 999 }) }), { min: 1, max: 100 }),
  country: optional(string({ pattern: /^[A-Za-z]{2}$/ })),
  couponCodes: withDefault(array(string({ min: 1 }), { max: 5 }), []),
});
