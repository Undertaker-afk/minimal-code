import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { readText } from "../http/body";
import { json } from "../http/respond";
import { DomainError } from "../util/result";
import type { EdiService } from "./service";
import { defaultPositionalSpec } from "./service";
import type { PositionalSpec } from "./types";

function specFromQuery(q: URLSearchParams): PositionalSpec {
  return {
    fieldSep: q.get("fieldSep") ?? defaultPositionalSpec.fieldSep,
    segmentSep: q.get("segmentSep") ?? defaultPositionalSpec.segmentSep,
    decimalSep: q.get("decimalSep") ?? defaultPositionalSpec.decimalSep,
    positional: q.get("positional") === "true",
  };
}

export function registerEdiRoutes(router: Router, svc: EdiService): void {
  /** POST /api/edi/parse - parse raw EDI text and return document structure */
  router.post("/api/edi/parse", async (ctx) => {
    const text = await readText(ctx.req, 512 * 1024);
    const spec = specFromQuery(ctx.query);
    const doc = svc.parse(text, spec);
    return json(doc);
  });

  /** POST /api/edi/validate - parse and validate */
  router.post("/api/edi/validate", async (ctx) => {
    const text = await readText(ctx.req, 512 * 1024);
    const spec = specFromQuery(ctx.query);
    const doc = svc.parse(text, spec);
    const result = svc.validate(doc, spec);
    return json(result);
  });

  /** POST /api/edi/format - format a JSON EDI document to text */
  router.post("/api/edi/format", async (ctx) => {
    const body = await ctx.req.json() as any;
    const spec = specFromQuery(ctx.query);
    const text = svc.format(body, spec);
    return new Response(text, { headers: { "content-type": "text/plain; charset=utf-8" } });
  });
}
