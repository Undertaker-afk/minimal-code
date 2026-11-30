import { DomainError, err, ok, type FieldIssue, type Result } from "./result";

/**
 * A tiny validation-schema library for untrusted JSON. Each schema parses `unknown`
 * into a typed value or reports issues with dotted paths (`address.zip`).
 */
export interface Schema<T> {
  parse(input: unknown, path?: string): Result<T, FieldIssue[]>;
}

export type Infer<S> = S extends Schema<infer T> ? T : never;

const fail = (path: string, message: string) => err([{ path: path || "(root)", message }]);

function schema<T>(parse: Schema<T>["parse"]): Schema<T> {
  return { parse };
}

export interface StringOpts {
  min?: number;
  max?: number;
  pattern?: RegExp;
  trim?: boolean;
}

export function string(opts: StringOpts = {}): Schema<string> {
  return schema((input, path = "") => {
    if (typeof input !== "string") return fail(path, "must be a string");
    const v = opts.trim === false ? input : input.trim();
    if (opts.min !== undefined && v.length < opts.min) return fail(path, opts.min === 1 ? "is required" : `must have at least ${opts.min} characters`);
    if (opts.max !== undefined && v.length > opts.max) return fail(path, `must have at most ${opts.max} characters`);
    if (opts.pattern && !opts.pattern.test(v)) return fail(path, "has an invalid format");
    return ok(v);
  });
}

export function int(opts: { min?: number; max?: number } = {}): Schema<number> {
  return schema((input, path = "") => {
    if (typeof input !== "number" || !Number.isInteger(input)) return fail(path, "must be an integer");
    if (opts.min !== undefined && input < opts.min) return fail(path, `must be >= ${opts.min}`);
    if (opts.max !== undefined && input > opts.max) return fail(path, `must be <= ${opts.max}`);
    return ok(input);
  });
}

export function number(opts: { min?: number; max?: number } = {}): Schema<number> {
  return schema((input, path = "") => {
    if (typeof input !== "number" || !Number.isFinite(input)) return fail(path, "must be a number");
    if (opts.min !== undefined && input < opts.min) return fail(path, `must be >= ${opts.min}`);
    if (opts.max !== undefined && input > opts.max) return fail(path, `must be <= ${opts.max}`);
    return ok(input);
  });
}

export function boolean(): Schema<boolean> {
  return schema((input, path = "") => (typeof input === "boolean" ? ok(input) : fail(path, "must be a boolean")));
}

export function literal<const T extends string>(...values: T[]): Schema<T> {
  return schema((input, path = "") =>
    typeof input === "string" && (values as string[]).includes(input) ? ok(input as T) : fail(path, `must be one of ${values.join(", ")}`),
  );
}

export function optional<T>(inner: Schema<T>): Schema<T | undefined> {
  return schema((input, path = "") => (input === undefined || input === null ? ok(undefined) : inner.parse(input, path)));
}

export function withDefault<T>(inner: Schema<T>, fallback: T): Schema<T> {
  return schema((input, path = "") => (input === undefined || input === null ? ok(fallback) : inner.parse(input, path)));
}

export function array<T>(item: Schema<T>, opts: { min?: number; max?: number } = {}): Schema<T[]> {
  return schema((input, path = "") => {
    if (!Array.isArray(input)) return fail(path, "must be an array");
    if (opts.min !== undefined && input.length < opts.min) return fail(path, `must have at least ${opts.min} items`);
    if (opts.max !== undefined && input.length > opts.max) return fail(path, `must have at most ${opts.max} items`);
    const out: T[] = [];
    const issues: FieldIssue[] = [];
    input.forEach((v, i) => {
      const r = item.parse(v, `${path}[${i}]`);
      if (r.ok) out.push(r.value);
      else issues.push(...r.error);
    });
    return issues.length ? err(issues) : ok(out);
  });
}

type Shape = Record<string, Schema<unknown>>;
type ObjectOf<S extends Shape> = { [K in keyof S]: Infer<S[K]> };

/** Object schema. Unknown keys are dropped. */
export function object<S extends Shape>(shape: S): Schema<ObjectOf<S>> {
  return schema((input, path = "") => {
    if (typeof input !== "object" || input === null || Array.isArray(input)) return fail(path, "must be an object");
    const out: Record<string, unknown> = {};
    const issues: FieldIssue[] = [];
    for (const [key, s] of Object.entries(shape)) {
      const r = s.parse((input as Record<string, unknown>)[key], path ? `${path}.${key}` : key);
      if (r.ok) {
        if (r.value !== undefined) out[key] = r.value;
      } else issues.push(...r.error);
    }
    return issues.length ? err(issues) : ok(out as ObjectOf<S>);
  });
}

/** Adds a custom check on top of a schema. */
export function refine<T>(inner: Schema<T>, check: (value: T) => string | undefined): Schema<T> {
  return schema((input, path = "") => {
    const r = inner.parse(input, path);
    if (!r.ok) return r;
    const problem = check(r.value);
    return problem ? fail(path, problem) : r;
  });
}

export const email = () => string({ min: 3, max: 254, pattern: /^[^\s@]+@[^\s@]+\.[^\s@]+$/ });

/** Parses or throws a DomainError("invalid") listing every issue. */
export function validate<T>(s: Schema<T>, input: unknown, what = "request"): T {
  const r = s.parse(input);
  if (r.ok) return r.value;
  const summary = r.error.map((i) => `${i.path} ${i.message}`).join("; ");
  throw DomainError.invalid(`invalid ${what}: ${summary}`, r.error);
}
