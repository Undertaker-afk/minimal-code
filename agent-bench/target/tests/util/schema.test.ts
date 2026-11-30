import { expect, test } from "bun:test";
import { DomainError } from "../../src/util/result";
import { array, email, int, literal, object, optional, refine, string, validate, withDefault } from "../../src/util/schema";

const address = object({
  line1: string({ min: 1, max: 80 }),
  zip: string({ pattern: /^\d{5}$/ }),
  floor: optional(int({ min: 0 })),
});

test("object parses, trims strings and drops unknown keys", () => {
  const r = address.parse({ line1: "  Hauptstr. 1 ", zip: "10115", extra: true });
  expect(r).toEqual({ ok: true, value: { line1: "Hauptstr. 1", zip: "10115" } });
});

test("issues carry dotted paths", () => {
  const s = object({ name: string({ min: 1 }), address });
  const r = s.parse({ name: "", address: { line1: "x", zip: "abc", floor: -1 } });
  expect(r.ok).toBe(false);
  if (!r.ok) expect(r.error.map((i) => i.path)).toEqual(["name", "address.zip", "address.floor"]);
});

test("arrays report the failing index", () => {
  const r = array(int()).parse([1, 2.5, 3]);
  expect(r).toEqual({ ok: false, error: [{ path: "[1]", message: "must be an integer" }] });
  expect(array(int(), { max: 2 }).parse([1, 2, 3]).ok).toBe(false);
});

test("literal, withDefault and refine", () => {
  expect(literal("day", "week").parse("week")).toEqual({ ok: true, value: "week" });
  expect(literal("day", "week").parse("year").ok).toBe(false);
  expect(withDefault(int(), 20).parse(undefined)).toEqual({ ok: true, value: 20 });
  const even = refine(int(), (n) => (n % 2 ? "must be even" : undefined));
  expect(even.parse(3)).toEqual({ ok: false, error: [{ path: "(root)", message: "must be even" }] });
});

test("validate throws a DomainError with all issues", () => {
  try {
    validate(object({ email: email(), qty: int({ min: 1 }) }), { email: "nope", qty: 0 }, "signup");
    throw new Error("expected throw");
  } catch (e) {
    expect(e).toBeInstanceOf(DomainError);
    const d = e as DomainError;
    expect(d.status).toBe(400);
    expect(d.message).toStartWith("invalid signup:");
    expect(d.issues).toHaveLength(2);
  }
});
