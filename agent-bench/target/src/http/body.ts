import { DomainError } from "../util/result";
import { validate, type Schema } from "../util/schema";
import type { RouteContext } from "./context";

export const DEFAULT_BODY_LIMIT = 64 * 1024;

/** Reads the request body as text, enforcing a byte limit. */
export async function readText(req: Request, limit = DEFAULT_BODY_LIMIT): Promise<string> {
  const declared = Number(req.headers.get("content-length") ?? "0");
  if (declared > limit) throw new DomainError("too_large", `request body exceeds ${limit} bytes`);
  const text = await req.text();
  if (new TextEncoder().encode(text).byteLength > limit) throw new DomainError("too_large", `request body exceeds ${limit} bytes`);
  return text;
}

/** Parses a JSON body; an empty body counts as `{}`. */
export async function readJson(ctx: RouteContext, limit = DEFAULT_BODY_LIMIT): Promise<unknown> {
  const text = await readText(ctx.req, limit);
  if (text.trim() === "") return {};
  try {
    return JSON.parse(text);
  } catch {
    throw DomainError.invalid("request body must be valid JSON");
  }
}

/** Reads and validates a JSON body against a schema. */
export async function readBody<T>(ctx: RouteContext, schema: Schema<T>, limit = DEFAULT_BODY_LIMIT): Promise<T> {
  return validate(schema, await readJson(ctx, limit), "body");
}
