/** Extracts the token from `Authorization: Bearer <token>`; anything else yields undefined. */
export function bearerToken(header: string | null): string | undefined {
  if (!header) return undefined;
  const m = header.match(/^Bearer[ \t]+([A-Za-z0-9\-._~+/]+=*)[ \t]*$/i);
  return m?.[1];
}

/** Client address used for rate limiting: first `x-forwarded-for` hop, else "local". */
export function clientIp(req: Request): string {
  const first = req.headers.get("x-forwarded-for")?.split(",")[0]?.trim();
  return first || "local";
}
