/** Response helpers for the /api routes. */
const JSON_TYPE = { "content-type": "application/json; charset=utf-8" };

export function json(body: unknown, status = 200, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), { status, headers: { ...JSON_TYPE, ...headers } });
}

export const created = (body: unknown, location?: string): Response => json(body, 201, location ? { location } : {});

export const noContent = (): Response => new Response(null, { status: 204 });

export function csvResponse(text: string, filename: string): Response {
  return new Response(text, {
    headers: { "content-type": "text/csv; charset=utf-8", "content-disposition": `attachment; filename="${filename}"` },
  });
}

export function ndjsonResponse(lines: string): Response {
  return new Response(lines, { headers: { "content-type": "application/x-ndjson; charset=utf-8" } });
}

export function problem(status: number, code: string, message: string, extra: Record<string, unknown> = {}): Response {
  return json({ error: message, code, ...extra }, status);
}
