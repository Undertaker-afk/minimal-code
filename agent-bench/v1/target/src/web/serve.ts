import { readdir } from "node:fs/promises";
import { join } from "node:path";
import { CLIENT_PATTERNS } from "./client/paths";
import { matchPattern } from "./client/core/router";

const WEB_DIR = import.meta.dir;
const STYLESHEETS = ["tokens.css", "base.css", "layout.css", "components.css", "pages.css"];

export const CONTENT_SECURITY_POLICY = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self' data:",
  "connect-src 'self'",
  "font-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'self'",
  "frame-ancestors 'none'",
].join("; ");

interface StaticAsset {
  body: string;
  type: string;
  etag: string;
  cacheControl: string;
}

function asset(body: string, type: string, cacheControl = "no-cache"): StaticAsset {
  return { body, type, cacheControl, etag: `"${Bun.hash(body).toString(36)}"` };
}

async function bundleClient(): Promise<string> {
  const result = await Bun.build({
    entrypoints: [join(WEB_DIR, "client/main.ts")],
    target: "browser",
    minify: true,
  });
  if (!result.success) {
    const logs = result.logs.map((l) => String(l)).join("\n");
    throw new Error(`web client bundle failed:\n${logs}`);
  }
  const entry = result.outputs.find((o) => o.kind === "entry-point") ?? result.outputs[0];
  return entry.text();
}

async function loadImages(): Promise<Map<string, StaticAsset>> {
  const dir = join(WEB_DIR, "assets/img");
  const images = new Map<string, StaticAsset>();
  for (const name of await readdir(dir)) {
    if (!name.endsWith(".svg")) continue;
    const body = await Bun.file(join(dir, name)).text();
    images.set(`/assets/img/${name}`, asset(body, "image/svg+xml", "public, max-age=86400"));
  }
  return images;
}

function isClientRoute(pathname: string): boolean {
  return CLIENT_PATTERNS.some((pattern) => matchPattern(pattern, pathname) !== null);
}

const SECURITY_HEADERS = {
  "x-content-type-options": "nosniff",
  "referrer-policy": "same-origin",
};

function respond(req: Request, a: StaticAsset, extra: Record<string, string> = {}): Response {
  const headers = { "content-type": a.type, etag: a.etag, "cache-control": a.cacheControl, ...SECURITY_HEADERS, ...extra };
  if (req.headers.get("if-none-match") === a.etag) return new Response(null, { status: 304, headers });
  return new Response(req.method === "HEAD" ? null : a.body, { status: 200, headers });
}

/**
 * Builds the storefront once and returns a handler that serves the SPA shell, the bundle,
 * styles and images. Returns `undefined` for every other request so the API can answer.
 */
export async function createWebHandler(): Promise<(req: Request) => Promise<Response | undefined>> {
  const css = await Promise.all(STYLESHEETS.map((f) => Bun.file(join(WEB_DIR, "styles", f)).text()));
  const files = new Map<string, StaticAsset>([
    ["/assets/app.js", asset(await bundleClient(), "text/javascript; charset=utf-8")],
    ["/assets/app.css", asset(css.join("\n"), "text/css; charset=utf-8")],
    ["/favicon.svg", asset(await Bun.file(join(WEB_DIR, "assets/favicon.svg")).text(), "image/svg+xml", "public, max-age=86400")],
    ...(await loadImages()),
  ]);
  const html = asset(await Bun.file(join(WEB_DIR, "index.html")).text(), "text/html; charset=utf-8");

  return async (req) => {
    if (req.method !== "GET" && req.method !== "HEAD") return undefined;
    const { pathname } = new URL(req.url);
    const file = files.get(pathname);
    if (file) return respond(req, file);
    if (isClientRoute(pathname)) return respond(req, html, { "content-security-policy": CONTENT_SECURITY_POLICY });
    return undefined;
  };
}
